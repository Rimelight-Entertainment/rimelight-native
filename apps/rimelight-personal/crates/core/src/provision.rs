//! Sets up one Rimelight Personal backend in the owner's Cloudflare account, through the Cloudflare API, with the
//! OAuth token from [`crate::cf_oauth`], and updates one that is already deployed.
//!
//! Setup first reads the deployed Worker and checks every mail domain without writing anything. Then it runs these steps
//! in order: D1 database, schema, R2 bucket, the workers.dev subdomain, a first Worker upload without an audience, the
//! workers.dev route, the Access application for the Worker's address, the cron schedules, a second Worker upload that
//! carries the audience and the version stamp, and the mail routing. [`provision`] runs them
//! through the [`Cloudflare`] trait, so the sequence is tested against a fake and never touches a real account in tests.
//!
//! An update changes a backend that is already deployed, and only the one the app is connected to. [`check_update`]
//! reads everything and writes nothing. [`apply_update`] re-reads what [`check_update`] found, and refuses to write
//! if it has changed.
//!
//! Each step checks for what it would create first, so running setup again reuses what exists.

use serde_json::{Value, json};

pub const API_BASE: &str = "https://api.cloudflare.com/client/v4";
/// The Worker and resource name every owner's instance uses. It is per account, so there is no clash across owners.
pub const NAME: &str = "rimelight-personal";
/// The Worker's module name inside the upload.
pub const MODULE_NAME: &str = "fetch.js";
/// The Worker's cron schedules: the daily trash clean-up, the notification producers and the mail scheduler. Each one must
/// match a `CRON_*` constant in `worker/src/fetch.ts`, which picks the job by its schedule. A Worker upload does not set
/// them, and setting them replaces the whole list, so every schedule the Worker handles goes here (and the same list is in
/// `worker/cloudflare.config.ts` and `worker/wrangler.bundle.jsonc`).
pub const CRONS: &[&str] = &["0 3 * * *", "*/15 * * * *", "*/5 * * * *"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CfMethod {
    Get,
    Post,
    Put,
    Patch,
}

/// The body of one API call.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    None,
    Json(Value),
    /// A Worker upload: the metadata part and the module, sent as `multipart/form-data`.
    WorkerUpload {
        metadata: Value,
        module: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CfError {
    /// The API answered with an error. `code` is Cloudflare's error code when it gave one.
    Api {
        status: u16,
        code: Option<u64>,
        message: String,
    },
    /// The request could not be sent or answered.
    Transport(String),
    /// The answer did not have the shape the step needs.
    Shape(String),
}

impl std::fmt::Display for CfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Api {
                status,
                code,
                message,
            } => match code {
                Some(c) => write!(f, "Cloudflare answered {status} ({c}): {message}"),
                None => write!(f, "Cloudflare answered {status}: {message}"),
            },
            Self::Transport(e) => write!(f, "could not reach Cloudflare: {e}"),
            Self::Shape(e) => write!(f, "unexpected answer from Cloudflare: {e}"),
        }
    }
}

/// One API call, relative to [`API_BASE`]. The real implementation sends it with the bearer token; tests use a fake.
pub trait Cloudflare {
    fn call(&self, method: CfMethod, path: &str, body: Body) -> Result<Value, CfError>;
}

/// What the setup needs from the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub account_id: String,
    /// The owner's email: the Access policy's only allowed identity, and the owner id stored on the rows.
    pub owner_email: String,
    /// The compiled Worker (the `fetch.js` module).
    pub bundle: Vec<u8>,
    /// Whether the account can send mail (Workers Paid). Receiving works on every plan. None keeps the value the deployed
    /// Worker has (false when it has none yet), so a re-run never switches sending off by accident.
    pub sending_enabled: Option<bool>,
    /// The domains whose mail the Worker receives. Each must be a zone on the account. None keeps the domains the deployed
    /// Worker has (none when it has none yet), so a re-run never clears them by accident.
    pub mail_domains: Option<Vec<String>>,
    /// The app's version. The backend is stamped with it once setup has succeeded (see [`Stamp`]).
    pub app_version: String,
}

/// The version and build written on a backend once it is fully set up. The app reads them back from `GET /api/meta`.
/// The stamp is written last, so a backend that has it has everything the stamp vouches for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub version: String,
    pub build: String,
}

/// Every D1 migration, in the order it runs. A new `worker/drizzle/*.sql` file is added to the end of this list, and
/// nothing else. Each name is recorded in `personal_migrations` once applied, so a re-run skips it.
pub const MIGRATIONS: &[(&str, &str)] = &[
    (
        "0000_personal_backend",
        include_str!("../../../worker/drizzle/0000_personal_backend.sql"),
    ),
    (
        "0001_notifications",
        include_str!("../../../worker/drizzle/0001_notifications.sql"),
    ),
    (
        "0002_mail",
        include_str!("../../../worker/drizzle/0002_mail.sql"),
    ),
    (
        "0003_canvases",
        include_str!("../../../worker/drizzle/0003_canvases.sql"),
    ),
];

/// The ledger that records applied migrations.
const LEDGER: &str = "personal_migrations";

/// The result: where the backend answers, and the values the app stores with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provisioned {
    pub api_base: String,
    pub access_aud: String,
    pub team_domain: String,
    pub database_id: String,
    /// The mail domains whose Email Routing is not `ready` yet. Cloudflare sets DNS in the background, so their mail
    /// starts arriving later. Empty when every domain is ready (or there are none).
    pub mail_pending: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvisionError {
    /// The Cloudflare account has no Zero Trust organisation yet, which the Access step needs. The owner creates it once
    /// in the dashboard; the app shows the step.
    NoAccessOrganisation,
    /// The account has no workers.dev subdomain yet. The owner sets it once in the dashboard.
    NoWorkersSubdomain,
    /// A mail domain is not a zone on this account, so its mail cannot be routed. The owner adds the domain to Cloudflare.
    NoZoneForDomain {
        domain: String,
    },
    /// A mail domain cannot be routed, and the read-only checks found it before anything was changed. `problem` says why.
    MailPreflight {
        domain: String,
        problem: String,
    },
    /// Cloudflare refused to turn on Email Routing because the domain has MX records of another provider (error 2008).
    MxConflict {
        domain: String,
    },
    /// A read or write for one mail domain failed.
    MailStep {
        domain: String,
        step: &'static str,
        error: CfError,
    },
    /// The Worker's cron schedules were refused.
    Schedules {
        error: CfError,
    },
    /// The account does not hold the backend this app is connected to. Nothing was changed.
    WrongBackend,
    /// The deployed backend is newer than this app, so an update from this app would take it back. Nothing was changed.
    NewerBackend,
    /// The backend changed between checking an update and applying it, so nothing was written. Check again.
    BackendChanged,
    Api {
        step: &'static str,
        error: CfError,
    },
}

impl std::fmt::Display for ProvisionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAccessOrganisation => write!(
                f,
                "This Cloudflare account has no Zero Trust team yet. Create one in the Cloudflare dashboard, then run setup again."
            ),
            Self::NoWorkersSubdomain => write!(
                f,
                "This Cloudflare account has no workers.dev subdomain yet. Set one in the Cloudflare dashboard, then run setup again."
            ),
            Self::NoZoneForDomain { domain } => write!(
                f,
                "{domain} is not a zone on this Cloudflare account. Add the domain to Cloudflare, then run setup again."
            ),
            Self::MailPreflight { domain, problem } => {
                write!(f, "{domain} was not set up: {problem} Nothing was changed.")
            }
            Self::MxConflict { domain } => write!(
                f,
                "{domain} was not set up: it has MX records from another mail provider, so Cloudflare Email Routing cannot be turned on for it. Remove those MX records, then run setup again."
            ),
            Self::MailStep {
                domain,
                step,
                error,
            } => write!(f, "{step} for {domain} failed: {error}"),
            Self::Schedules { error } => write!(
                f,
                "setting the backend's 3 cron schedules failed: {error}. On Workers Free an account allows 5 cron triggers in total, so other Workers on this account may be using them."
            ),
            Self::WrongBackend => write!(
                f,
                "This Cloudflare account does not hold the backend this app is connected to. Sign in with the account it was set up in. Nothing was changed."
            ),
            Self::NewerBackend => write!(
                f,
                "The backend is newer than this app, so update the app first. Nothing was changed."
            ),
            Self::BackendChanged => write!(
                f,
                "The backend changed while the update was being prepared, so nothing was changed. Try again."
            ),
            Self::Api { step, error } => write!(f, "{step} failed: {error}"),
        }
    }
}

/// The update the app asks for: the new Worker, and the backend it is connected to.
pub struct UpdatePlan {
    pub account_id: String,
    /// The compiled Worker (the `fetch.js` module) of the new app.
    pub bundle: Vec<u8>,
    pub app_version: String,
    /// The instance this copy of the app is connected to, as `https://<host>/api`.
    pub api_base: String,
    /// The Access audience of that instance.
    pub access_aud: String,
}

impl std::fmt::Debug for UpdatePlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The bundle is not printed: it is large, and it is not secret.
        f.debug_struct("UpdatePlan")
            .field("account_id", &self.account_id)
            .field("bundle_bytes", &self.bundle.len())
            .field("app_version", &self.app_version)
            .field("api_base", &self.api_base)
            .field("access_aud", &self.access_aud)
            .finish()
    }
}

/// An update that [`check_update`] found safe to apply. [`apply_update`] refuses it if the backend has changed since.
/// Only the desktop app applies updates, so its fields are not all read in the web build.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct ReadyUpdate {
    account_id: String,
    bundle: Vec<u8>,
    app_version: String,
    /// The deployed D1 database the pending migrations run on.
    database_id: String,
    /// The migration tag the backend is deployed at (None when it has none yet).
    tag: Option<String>,
    /// The names of the migrations still to run, in order.
    pending: Vec<&'static str>,
    /// The Durable Object migration to send with the first upload, if one is due.
    migration: Option<Value>,
    /// Plain sentences for each thing the update permanently deletes. Empty when nothing is deleted.
    deletes: Vec<String>,
}

impl ReadyUpdate {
    /// What the update permanently deletes, one sentence each. Empty when nothing is deleted.
    pub fn deletes(&self) -> &[String] {
        &self.deletes
    }
}

impl std::fmt::Debug for ReadyUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The bundle is left out, as in UpdatePlan.
        f.debug_struct("ReadyUpdate")
            .field("account_id", &self.account_id)
            .field("app_version", &self.app_version)
            .field("database_id", &self.database_id)
            .field("tag", &self.tag)
            .field("pending", &self.pending)
            .field("deletes", &self.deletes)
            .finish_non_exhaustive()
    }
}

fn account(account_id: &str, rest: &str) -> String {
    format!("/accounts/{account_id}{rest}")
}

/// Splits drizzle's migration into statements, dropping blank and comment-only chunks.
pub fn split_statements(sql: &str) -> Vec<String> {
    sql.split("--> statement-breakpoint")
        .map(|chunk| chunk.trim().to_owned())
        .filter(|chunk| {
            chunk
                .lines()
                .any(|line| !line.trim().is_empty() && !line.trim_start().starts_with("--"))
        })
        .collect()
}

fn run_sql(
    cf: &dyn Cloudflare,
    account_id: &str,
    database_id: &str,
    sql: &str,
    step: &'static str,
) -> Result<Value, ProvisionError> {
    cf.call(
        CfMethod::Post,
        &account(account_id, &format!("/d1/database/{database_id}/query")),
        Body::Json(json!({ "sql": sql })),
    )
    .map_err(|error| ProvisionError::Api { step, error })
}

fn ledger_names(answer: &Value) -> Vec<String> {
    answer
        .get("result")
        .and_then(Value::as_array)
        .and_then(|sets| sets.first())
        .and_then(|set| set.get("results"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// What the database's ledger says, read without writing: the names recorded as applied, and whether the database has
/// any table besides the ledger.
struct Ledger {
    applied: Vec<String>,
    has_tables: bool,
}

impl Ledger {
    /// A database with tables but no ledger rows predates the ledger, so it already has the first migration. That one is
    /// recorded, not re-run.
    fn predates_ledger(&self) -> bool {
        self.has_tables && self.applied.is_empty()
    }

    /// The migrations still to run, in list order.
    fn pending(&self) -> Vec<(&'static str, &'static str)> {
        let predates = self.predates_ledger();
        MIGRATIONS
            .iter()
            .enumerate()
            .filter(|(index, (name, _))| {
                !(predates && *index == 0)
                    && !self.applied.iter().any(|done| done.as_str() == *name)
            })
            .map(|(_, migration)| *migration)
            .collect()
    }
}

/// Reads the ledger with SELECT queries only. The ledger table is looked for first, and its names are read only when it
/// exists, so a check never creates it.
fn read_ledger(
    cf: &dyn Cloudflare,
    account_id: &str,
    database_id: &str,
    step: &'static str,
) -> Result<Ledger, ProvisionError> {
    let exists = run_sql(
        cf,
        account_id,
        database_id,
        &format!(
            "SELECT count(*) AS n FROM sqlite_master WHERE type = 'table' AND name = '{LEDGER}'"
        ),
        step,
    )?;
    let applied = if row_count(&exists) > 0 {
        ledger_names(&run_sql(
            cf,
            account_id,
            database_id,
            &format!("SELECT name FROM {LEDGER}"),
            step,
        )?)
    } else {
        Vec::new()
    };
    let tables = run_sql(
        cf,
        account_id,
        database_id,
        &format!(
            "SELECT count(*) AS n FROM sqlite_master WHERE type = 'table' AND name <> '{LEDGER}'"
        ),
        step,
    )?;
    Ok(Ledger {
        applied,
        has_tables: row_count(&tables) > 0,
    })
}

/// Runs the migrations the ledger says are pending, and records each one after it succeeds. Creates the ledger first.
#[cfg(not(target_arch = "wasm32"))]
fn migrate(
    cf: &dyn Cloudflare,
    account_id: &str,
    database_id: &str,
    ledger: &Ledger,
) -> Result<(), ProvisionError> {
    run_sql(
        cf,
        account_id,
        database_id,
        &format!("CREATE TABLE IF NOT EXISTS {LEDGER} (name TEXT PRIMARY KEY NOT NULL)"),
        "preparing the schema",
    )?;
    if ledger.predates_ledger() {
        run_sql(
            cf,
            account_id,
            database_id,
            &record_sql(MIGRATIONS[0].0),
            "recording the schema",
        )?;
    }
    for (name, sql) in ledger.pending() {
        // One call per migration, with its ledger row last: Cloudflare runs the statements as one batch, so a lost
        // connection between calls cannot leave a migration half recorded.
        let mut batch = split_statements(sql);
        batch.push(record_sql(name));
        let batch: Vec<&str> = batch
            .iter()
            .map(|statement| statement.trim().trim_end_matches(';'))
            .collect();
        let sql = format!("{};", batch.join(";\n"));
        run_sql(cf, account_id, database_id, &sql, "applying the schema")?;
    }
    Ok(())
}

/// The statement that records a migration as applied.
#[cfg(not(target_arch = "wasm32"))]
fn record_sql(name: &str) -> String {
    format!("INSERT INTO {LEDGER} (name) VALUES ('{name}')")
}

/// Brings the database up to the newest migration. Used by setup.
#[cfg(not(target_arch = "wasm32"))]
fn apply_migrations(
    cf: &dyn Cloudflare,
    account_id: &str,
    database_id: &str,
) -> Result<(), ProvisionError> {
    let ledger = read_ledger(cf, account_id, database_id, "checking the schema")?;
    migrate(cf, account_id, database_id, &ledger)
}

/// The bindings the Worker needs. `policy_aud` is empty until the Access application exists, and a Worker with an
/// empty audience refuses every request, by design. `stamp` is written only by the last upload of a setup or update, once
/// everything it vouches for has succeeded.
pub fn bindings(
    plan: &Plan,
    database_id: &str,
    policy_aud: &str,
    team_domain: &str,
    stamp: Option<&Stamp>,
) -> Value {
    let sending = if plan.sending_enabled.unwrap_or(false) {
        "true"
    } else {
        "false"
    };
    let domains = plan.mail_domains.as_deref().unwrap_or_default().join(",");
    let mut list = vec![
        json!({ "type": "d1", "name": "DB", "id": database_id }),
        json!({ "type": "r2_bucket", "name": "PERSONAL_BLOB", "bucket_name": NAME }),
        json!({ "type": "r2_bucket", "name": "MAIL_BLOB", "bucket_name": NAME }),
        json!({ "type": "durable_object_namespace", "name": "INBOX", "class_name": "InboxDO" }),
        json!({ "type": "durable_object_namespace", "name": "MAIL_EVENTS", "class_name": "MailEventsDO" }),
        json!({ "type": "durable_object_namespace", "name": "CANVAS_ROOM", "class_name": "CanvasRoom" }),
        json!({ "type": "send_email", "name": "EMAIL" }),
        json!({ "type": "plain_text", "name": "POLICY_AUD", "text": policy_aud }),
        json!({ "type": "plain_text", "name": "TEAM_DOMAIN", "text": team_domain }),
        json!({ "type": "plain_text", "name": "DOMAINS", "text": domains }),
        json!({ "type": "plain_text", "name": "SENDING_ENABLED", "text": sending }),
        json!({ "type": "secret_text", "name": "PERSONAL_OWNER_ID", "text": plan.owner_email }),
    ];
    if let Some(stamp) = stamp {
        list.push(
            json!({ "type": "plain_text", "name": "BACKEND_VERSION", "text": stamp.version }),
        );
        list.push(json!({ "type": "plain_text", "name": "BACKEND_BUILD", "text": stamp.build }));
    }
    Value::Array(list)
}

/// The metadata of a Worker upload: the main module, the compatibility date, the bindings, the Durable Object migration
/// when one is due, and the declared Durable Object classes.
pub fn worker_metadata(bindings: Value, migrations: Option<Value>) -> Value {
    let mut metadata = json!({
        "main_module": MODULE_NAME,
        "compatibility_date": "2026-10-01",
        "bindings": bindings,
        // Every provisioned Durable Object class must be declared, or the upload is refused.
        "exports": {
            "InboxDO": { "type": "durable-object", "storage": "sqlite" },
            "MailEventsDO": { "type": "durable-object", "storage": "sqlite" },
            "CanvasRoom": { "type": "durable-object", "storage": "sqlite" },
        },
        "observability": { "enabled": true },
    });
    if let Some(migrations) = migrations {
        metadata["migrations"] = migrations;
    }
    metadata
}

/// The Durable Object migration to send, given the migration tag the Worker is deployed at (None when it has none yet).
/// A new Worker creates the mail and canvas classes. A v1 Worker deletes `MailboxDO` and creates them. A v2 Worker creates
/// `CanvasRoom`. A v3 Worker needs nothing.
pub fn migration_metadata(tag: Option<&str>) -> Result<Option<Value>, CfError> {
    match tag {
        None => Ok(Some(json!({
            "new_tag": "v3",
            "new_sqlite_classes": ["InboxDO", "MailEventsDO", "CanvasRoom"],
        }))),
        Some("v1") => Ok(Some(json!({
            "old_tag": "v1",
            "new_tag": "v3",
            "steps": [
                { "deleted_classes": ["MailboxDO"] },
                { "new_sqlite_classes": ["InboxDO", "MailEventsDO", "CanvasRoom"] },
            ],
        }))),
        Some("v2") => Ok(Some(json!({
            "old_tag": "v2",
            "new_tag": "v3",
            "steps": [
                { "new_sqlite_classes": ["CanvasRoom"] },
            ],
        }))),
        Some("v3") => Ok(None),
        Some(other) => Err(CfError::Shape(format!("unknown migration tag {other}"))),
    }
}

/// Runs the setup against `cf`. Returns where the backend answers and the values the app stores.
#[cfg(not(target_arch = "wasm32"))]
pub fn provision(cf: &dyn Cloudflare, plan: &Plan) -> Result<Provisioned, ProvisionError> {
    let api = |step: &'static str| move |error: CfError| ProvisionError::Api { step, error };
    let account_id = plan.account_id.as_str();

    // 0. Read-only: the deployed values, then every mail domain's checks. Nothing below runs unless all of them pass, so a
    // blocked domain changes nothing in the account.
    let deployed = deployed_settings(cf, account_id).map_err(api("finding the backend"))?;
    let resolved = with_deployed_mail(plan, &deployed);
    let plan = &resolved;
    let mail = plan
        .mail_domains
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|domain| check_mail_domain(cf, domain))
        .collect::<Result<Vec<_>, _>>()?;

    // 1. D1 database: reuse by name, otherwise create.
    let database_id = match find_by_name(cf, &account(account_id, "/d1/database"), NAME)
        .map_err(api("finding the database"))?
    {
        Some(id) => id,
        None => {
            let created = cf
                .call(
                    CfMethod::Post,
                    &account(account_id, "/d1/database"),
                    Body::Json(json!({ "name": NAME })),
                )
                .map_err(api("creating the database"))?;
            string_at(&created, &["uuid"]).map_err(api("creating the database"))?
        }
    };

    // 2. Schema: every migration not yet recorded in the ledger, in list order.
    apply_migrations(cf, account_id, &database_id)?;

    // 3. R2 bucket: reuse by name, otherwise create.
    let buckets = cf
        .call(
            CfMethod::Get,
            &account(account_id, "/r2/buckets"),
            Body::None,
        )
        .map_err(api("finding the storage bucket"))?;
    if !has_bucket(&buckets, NAME) {
        cf.call(
            CfMethod::Post,
            &account(account_id, "/r2/buckets"),
            Body::Json(json!({ "name": NAME })),
        )
        .map_err(api("creating the storage bucket"))?;
    }

    // 4. workers.dev subdomain: needed for the Worker's address.
    let subdomain = cf
        .call(
            CfMethod::Get,
            &account(account_id, "/workers/subdomain"),
            Body::None,
        )
        .map_err(api("reading the workers.dev subdomain"))?;
    let subdomain =
        string_at(&subdomain, &["subdomain"]).map_err(|_| ProvisionError::NoWorkersSubdomain)?;
    let host = format!("{NAME}.{subdomain}.workers.dev");

    // 5. Worker, first upload: without an audience yet, so every request is refused until step 9. The Durable Object
    // migration follows the tag the Worker is deployed at, and is sent once: the second upload is only an update. The mail
    // values the plan leaves out come from the deployed Worker, so the uploads keep them. No stamp yet.
    let migrations = migration_metadata(deployed.migration_tag.as_deref())
        .map_err(api("choosing the backend's migration"))?;
    upload_worker(
        cf,
        account_id,
        &plan.bundle,
        bindings(plan, &database_id, "", "", None),
        migrations,
    )
    .map_err(api("uploading the backend"))?;

    // 6. Turn on the workers.dev route for it.
    cf.call(
        CfMethod::Post,
        &account(account_id, &format!("/workers/scripts/{NAME}/subdomain")),
        Body::Json(json!({ "enabled": true, "previews_enabled": false })),
    )
    .map_err(api("turning on the workers.dev route"))?;

    // 7. Access: the team, then the application for the Worker's address with the owner as the only allowed identity.
    let org = cf
        .call(
            CfMethod::Get,
            &account(account_id, "/access/organizations"),
            Body::None,
        )
        .map_err(api("reading the Zero Trust team"))?;
    let team_domain =
        string_at(&org, &["auth_domain"]).map_err(|_| ProvisionError::NoAccessOrganisation)?;

    // Reuse the application for this address when it exists; otherwise create it.
    let access_aud = match find_access_app(cf, account_id, &host)
        .map_err(api("finding the Access application"))?
    {
        Some(aud) => aud,
        None => {
            let app = cf
                .call(
                    CfMethod::Post,
                    &account(account_id, "/access/apps"),
                    Body::Json(json!({
                        "name": NAME,
                        "domain": host,
                        "type": "self_hosted",
                        "session_duration": "24h",
                        "policies": [{
                            "name": "owner only",
                            "decision": "allow",
                            "precedence": 1,
                            "include": [{ "email": { "email": plan.owner_email } }],
                            "exclude": [],
                            "require": [],
                        }],
                    })),
                )
                .map_err(api("creating the Access application"))?;
            string_at(&app, &["aud"]).map_err(api("creating the Access application"))?
        }
    };

    // 8. Cron schedules: the whole list is replaced, so running setup again also updates an existing Worker. This comes
    // before the stamp, so the stamp is written only once the schedules are in place.
    set_crons(cf, account_id).map_err(|error| ProvisionError::Schedules { error })?;

    // 9. Worker, second upload: now with the audience and team, so the owner's sign-in is accepted. This upload carries
    // the version stamp, because everything the stamp vouches for has succeeded.
    let stamp = Stamp {
        version: plan.app_version.clone(),
        build: build_id(&plan.bundle),
    };
    let second = bindings(
        plan,
        &database_id,
        &access_aud,
        &format!("https://{team_domain}"),
        Some(&stamp),
    );
    upload_worker(cf, account_id, &plan.bundle, second, None)
        .map_err(api("setting the backend's sign-in"))?;

    // 10. Mail: route each mail domain to the Worker. Receiving works on every plan; sending needs `sending_enabled`.
    let mail_pending = route_mail(cf, &mail)?;

    Ok(Provisioned {
        api_base: format!("https://{host}/api"),
        access_aud,
        team_domain: format!("https://{team_domain}"),
        database_id,
        mail_pending,
    })
}

/// The Worker's cron schedules, set as one list.
#[cfg(not(target_arch = "wasm32"))]
fn set_crons(cf: &dyn Cloudflare, account_id: &str) -> Result<(), CfError> {
    let schedules: Vec<Value> = CRONS.iter().map(|cron| json!({ "cron": cron })).collect();
    cf.call(
        CfMethod::Put,
        &account(account_id, &format!("/workers/scripts/{NAME}/schedules")),
        Body::Json(Value::Array(schedules)),
    )
    .map(|_| ())
}

/// A mail domain whose read-only checks passed: its zone, whether Email Routing is on, and what its catch-all must become.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct MailDomain {
    name: String,
    zone_id: String,
    routing_on: bool,
    catch_all: CatchAll,
}

/// The catch-all rule as it stands. Only `Replace` is written; `AlreadyWorker` is left as it is.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatchAll {
    /// No rule yet, a disabled rule, or a rule that drops mail: this app's rule replaces it.
    Replace,
    /// The rule is on and already sends every address to this Worker.
    AlreadyWorker,
}

/// The Email Routing status Cloudflare reports once the domain can receive mail.
#[cfg(not(target_arch = "wasm32"))]
const MAIL_READY: &str = "ready";

/// Read-only checks for one mail domain, run before any write. Only a 404 from the routing calls means "never set up";
/// every other error stops setup, because it does not show that the domain is safe.
#[cfg(not(target_arch = "wasm32"))]
fn check_mail_domain(cf: &dyn Cloudflare, domain: &str) -> Result<MailDomain, ProvisionError> {
    let zone_id = find_by_name(cf, &format!("/zones?name={domain}"), domain)
        .map_err(|error| ProvisionError::MailStep {
            domain: domain.to_owned(),
            step: "finding the mail domain",
            error,
        })?
        .ok_or_else(|| ProvisionError::NoZoneForDomain {
            domain: domain.to_owned(),
        })?;

    let routing = read_or_unset(
        cf,
        &format!("/zones/{zone_id}/email/routing"),
        domain,
        "reading the mail routing",
    )?;
    let routing_on = match &routing {
        Some(answer) => answer
            .get("result")
            .and_then(|r| r.get("enabled"))
            .and_then(Value::as_bool)
            .ok_or_else(|| ProvisionError::MailStep {
                domain: domain.to_owned(),
                step: "reading the mail routing",
                error: CfError::Shape("no enabled flag in the answer".to_owned()),
            })?,
        None => false,
    };

    let records = cf
        .call(
            CfMethod::Get,
            &format!("/zones/{zone_id}/dns_records?type=MX&name={domain}"),
            Body::None,
        )
        .map_err(|error| ProvisionError::MailStep {
            domain: domain.to_owned(),
            step: "reading the MX records",
            error,
        })?;
    if mx_from_other_provider(&records) {
        return Err(ProvisionError::MailPreflight {
            domain: domain.to_owned(),
            problem: MX_PROBLEM.to_owned(),
        });
    }

    let rule = read_or_unset(
        cf,
        &format!("/zones/{zone_id}/email/routing/rules/catch_all"),
        domain,
        "reading the catch-all rule",
    )?;
    let catch_all =
        catch_all_state(rule.as_ref()).map_err(|problem| ProvisionError::MailPreflight {
            domain: domain.to_owned(),
            problem: problem.to_owned(),
        })?;

    Ok(MailDomain {
        name: domain.to_owned(),
        zone_id,
        routing_on,
        catch_all,
    })
}

/// The reason given when a domain has MX records of another provider.
#[cfg(not(target_arch = "wasm32"))]
const MX_PROBLEM: &str = "it has MX records from another mail provider, so Cloudflare Email Routing cannot be turned on for it. Remove those MX records, then run setup again.";

/// A GET for a routing resource. A 404 is `None`: the resource was never set up. Any other error is returned.
#[cfg(not(target_arch = "wasm32"))]
fn read_or_unset(
    cf: &dyn Cloudflare,
    path: &str,
    domain: &str,
    step: &'static str,
) -> Result<Option<Value>, ProvisionError> {
    match cf.call(CfMethod::Get, path, Body::None) {
        Ok(answer) => Ok(Some(answer)),
        Err(CfError::Api { status: 404, .. }) => Ok(None),
        Err(error) => Err(ProvisionError::MailStep {
            domain: domain.to_owned(),
            step,
            error,
        }),
    }
}

/// Whether any MX record of the zone points at another provider. Cloudflare's own records end in `.mx.cloudflare.net`.
#[cfg(not(target_arch = "wasm32"))]
fn mx_from_other_provider(answer: &Value) -> bool {
    answer
        .get("result")
        .and_then(Value::as_array)
        .is_some_and(|records| {
            records.iter().any(|record| {
                let content = record
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim_end_matches('.')
                    .to_lowercase();
                !content.ends_with(".mx.cloudflare.net")
            })
        })
}

/// Decides what the catch-all must become. A missing or disabled rule, or one that only drops mail, is replaced. A rule
/// that sends to this Worker is kept. Anything else (another address, another Worker) stops setup, so it is not
/// overwritten. The error is the reason for the owner.
#[cfg(not(target_arch = "wasm32"))]
fn catch_all_state(rule: Option<&Value>) -> Result<CatchAll, &'static str> {
    let Some(answer) = rule else {
        return Ok(CatchAll::Replace);
    };
    let rule = answer.get("result").unwrap_or(answer);
    match rule.get("enabled").and_then(Value::as_bool) {
        Some(false) => return Ok(CatchAll::Replace),
        Some(true) => {}
        None => return Err("its catch-all rule has no enabled flag, so it cannot be checked."),
    }
    let actions = rule
        .get("actions")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !actions.is_empty() && actions.iter().all(|action| action["type"] == "drop") {
        return Ok(CatchAll::Replace);
    }
    match actions {
        [only] if only["type"] == "worker" && only["value"] == json!([NAME]) => {
            Ok(CatchAll::AlreadyWorker)
        }
        _ => Err(
            "its catch-all rule sends mail somewhere other than this app. Change the rule to drop mail or to this app, then run setup again.",
        ),
    }
}

/// Routes the mail of each checked domain to the Worker. Turning on Email Routing adds the domain's MX and SPF records; it
/// never deletes or changes an MX record. Returns the domains whose routing is not `ready` yet.
#[cfg(not(target_arch = "wasm32"))]
fn route_mail(cf: &dyn Cloudflare, domains: &[MailDomain]) -> Result<Vec<String>, ProvisionError> {
    let mut pending = Vec::new();
    for mail in domains {
        let step_error = |step: &'static str| {
            let domain = mail.name.clone();
            move |error: CfError| ProvisionError::MailStep {
                domain: domain.clone(),
                step,
                error,
            }
        };
        if !mail.routing_on {
            // The documented replacement for the deprecated `POST .../email/routing/enable`, with an empty body.
            match cf.call(
                CfMethod::Post,
                &format!("/zones/{}/email/routing/dns", mail.zone_id),
                Body::Json(json!({})),
            ) {
                Ok(_) => {}
                Err(CfError::Api {
                    code: Some(2008), ..
                }) => {
                    return Err(ProvisionError::MxConflict {
                        domain: mail.name.clone(),
                    });
                }
                Err(error) => return Err(step_error("turning on mail routing")(error)),
            }
        }
        if mail.catch_all == CatchAll::Replace {
            cf.call(
                CfMethod::Put,
                &format!("/zones/{}/email/routing/rules/catch_all", mail.zone_id),
                Body::Json(json!({
                    "enabled": true,
                    "matchers": [{ "type": "all" }],
                    "actions": [{ "type": "worker", "value": [NAME] }],
                })),
            )
            .map_err(step_error("routing the mail to the backend"))?;
        }
        let status = cf
            .call(
                CfMethod::Get,
                &format!("/zones/{}/email/routing", mail.zone_id),
                Body::None,
            )
            .and_then(|answer| string_at(&answer, &["status"]))
            .map_err(step_error("reading the mail routing status"))?;
        if status != MAIL_READY {
            pending.push(mail.name.clone());
        }
    }
    Ok(pending)
}

/// Uploads the Worker with its bindings and, when one is due, its Durable Object migration.
#[cfg(not(target_arch = "wasm32"))]
fn upload_worker(
    cf: &dyn Cloudflare,
    account_id: &str,
    bundle: &[u8],
    bindings: Value,
    migrations: Option<Value>,
) -> Result<(), CfError> {
    // Without `strict`, Cloudflare silently drops an inherited binding it cannot find. That would lose the owner's id.
    let inherits = bindings
        .as_array()
        .is_some_and(|list| list.iter().any(|b| b["type"] == "inherit"));
    let query = if inherits {
        "?bindings_inherit=strict"
    } else {
        ""
    };
    let metadata = worker_metadata(bindings, migrations);
    cf.call(
        CfMethod::Put,
        &account(account_id, &format!("/workers/scripts/{NAME}{query}")),
        Body::WorkerUpload {
            metadata,
            module: bundle.to_vec(),
        },
    )
    .map(|_| ())
}

/// The version and build a backend is stamped with, as a stable id of this build. It depends on the bundle and on what the
/// backend is made of (the migrations, the cron schedules and the Worker's shape), so the same input always gives the same
/// id. It does not depend on the owner or on the app version.
#[cfg(not(target_arch = "wasm32"))]
pub fn build_id(bundle: &[u8]) -> String {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    // Each part is written with its length first, so two different sets of parts cannot give the same bytes.
    let mut part = |bytes: &[u8]| {
        hasher.update((bytes.len() as u64).to_be_bytes());
        hasher.update(bytes);
    };
    part(bundle);
    for (name, sql) in MIGRATIONS {
        part(name.as_bytes());
        // A Windows checkout has CRLF line endings. The id must not change with them.
        part(sql.replace("\r\n", "\n").as_bytes());
    }
    for cron in CRONS {
        part(cron.as_bytes());
    }
    let shape = worker_metadata(bindings(&placeholder_plan(), "", "", "", None), None);
    part(shape.to_string().as_bytes());
    let migration = migration_metadata(None)
        .ok()
        .flatten()
        .map(|m| m.to_string())
        .unwrap_or_default();
    part(migration.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A plan with fixed, empty values. Used where only the shape of the Worker matters, never for a real account.
#[cfg(not(target_arch = "wasm32"))]
fn placeholder_plan() -> Plan {
    Plan {
        account_id: String::new(),
        owner_email: String::new(),
        bundle: Vec::new(),
        sending_enabled: Some(false),
        mail_domains: Some(Vec::new()),
        app_version: String::new(),
    }
}

/// The bindings an update sends: `base` (what [`bindings`] gives for the new code), with the values the deployed Worker
/// holds kept where the update must not change them. Deployed bindings the new code does not read are dropped.
pub fn update_bindings(base: Value, deployed: &[Value]) -> Value {
    let base = base.as_array().cloned().unwrap_or_default();
    let kept: Vec<Value> = base
        .into_iter()
        .map(|mut binding| {
            let name = binding["name"].as_str().unwrap_or_default().to_owned();
            let kind = binding["type"].as_str().unwrap_or_default().to_owned();
            // Cloudflare never returns a secret's value, so the stored one is inherited.
            if name == "PERSONAL_OWNER_ID" {
                return json!({ "type": "inherit", "name": "PERSONAL_OWNER_ID" });
            }
            // The stamp is the new code's, so the update writes it.
            if name == "BACKEND_VERSION" || name == "BACKEND_BUILD" {
                return binding;
            }
            let Some(same) = deployed
                .iter()
                .find(|d| d["name"] == name.as_str() && d["type"] == kind.as_str())
            else {
                return binding;
            };
            match kind.as_str() {
                "plain_text" => copy_field(&mut binding, same, "text"),
                "json" => copy_field(&mut binding, same, "json"),
                "d1" => {
                    // Cloudflare returns the id as `id` or as `database_id`; the update sends `id`.
                    if let Some(id) = same.get("id").or_else(|| same.get("database_id")) {
                        binding["id"] = id.clone();
                    }
                }
                "r2_bucket" => copy_field(&mut binding, same, "bucket_name"),
                // Durable Object namespaces, send_email and everything else: the new code's value.
                _ => {}
            }
            binding
        })
        .collect();
    Value::Array(kept)
}

/// Copies `key` from the deployed binding into `target`, when the deployed binding has it.
fn copy_field(target: &mut Value, source: &Value, key: &str) {
    if let Some(value) = source.get(key) {
        target[key] = value.clone();
    }
}

/// The bindings an update builds on: the new code's, with the owner and mail values left to the deployed Worker.
#[cfg(not(target_arch = "wasm32"))]
fn update_base(database_id: &str, stamp: Option<&Stamp>) -> Value {
    bindings(&placeholder_plan(), database_id, "", "", stamp)
}

/// Whether `a` is a newer version than `b`. Both are read as major.minor.patch numbers. A missing or unreadable part is 0,
/// and anything after a '-' or '+' is ignored.
pub fn version_is_newer(a: &str, b: &str) -> bool {
    version_parts(a) > version_parts(b)
}

fn version_parts(version: &str) -> [u64; 3] {
    let core = version.split(['-', '+']).next().unwrap_or("");
    let mut parts = [0u64; 3];
    for (slot, part) in parts.iter_mut().zip(core.split('.')) {
        *slot = part.trim().parse().unwrap_or(0);
    }
    parts
}

/// Whether the deployed backend was written by a newer app than `app_version`.
fn runs_newer(settings: &Value, app_version: &str) -> bool {
    binding_text(settings, "BACKEND_VERSION")
        .is_some_and(|deployed| version_is_newer(&deployed, app_version))
}

/// Checks an update against the deployed backend, with reads only. The backend must be the one the app is connected to,
/// it must not be newer than the app, and the update lists what it permanently deletes. Nothing is written.
pub fn check_update(cf: &dyn Cloudflare, plan: UpdatePlan) -> Result<ReadyUpdate, ProvisionError> {
    let api = |step: &'static str| move |error: CfError| ProvisionError::Api { step, error };
    let account_id = plan.account_id.clone();

    // The address the app is connected to must be this account's backend, with the same sign-in audience.
    let subdomain = cf
        .call(
            CfMethod::Get,
            &account(&account_id, "/workers/subdomain"),
            Body::None,
        )
        .map_err(api("reading the workers.dev subdomain"))?;
    let Ok(subdomain) = string_at(&subdomain, &["subdomain"]) else {
        return Err(ProvisionError::WrongBackend);
    };
    let host = format!("{NAME}.{subdomain}.workers.dev");
    if format!("https://{host}/api") != plan.api_base.trim_end_matches('/') {
        return Err(ProvisionError::WrongBackend);
    }
    let aud =
        find_access_app(cf, &account_id, &host).map_err(api("finding the Access application"))?;
    if aud.as_deref() != Some(plan.access_aud.as_str()) {
        return Err(ProvisionError::WrongBackend);
    }

    // The deployed settings: the migration tag, the database the migrations run on, and the version the backend runs.
    let settings = read_settings(cf, &account_id)
        .map_err(api("reading the backend's settings"))?
        .ok_or(ProvisionError::WrongBackend)?;
    let (_, database_id) =
        deployed_backend(&settings).map_err(api("reading the backend's settings"))?;
    if runs_newer(&settings, &plan.app_version) {
        return Err(ProvisionError::NewerBackend);
    }

    // What the update does to the data: the Durable Object migration, and the pending SQL migrations.
    let tag = deployed_tag(cf, &account_id, &settings)
        .map_err(api("reading the backend's migration tag"))?;
    let ledger = read_ledger(cf, &account_id, &database_id, "checking the schema")?;
    let pending = ledger.pending();
    let migration =
        migration_metadata(tag.as_deref()).map_err(api("choosing the backend's migration"))?;

    let mut deletes = Vec::new();
    if let Some(migration) = &migration {
        deleted_class_sentences(migration, &mut deletes);
    }
    for (name, sql) in &pending {
        if is_destructive(sql) {
            deletes.push(format!(
                "The database migration {name} deletes data: it drops a table or column, deletes rows, or truncates a table."
            ));
        }
    }

    Ok(ReadyUpdate {
        account_id,
        bundle: plan.bundle,
        app_version: plan.app_version,
        database_id,
        tag,
        pending: pending.iter().map(|(name, _)| *name).collect(),
        migration,
        deletes,
    })
}

/// Applies an update that [`check_update`] found. It first re-reads the deployed migration tag, database and pending
/// migrations, and refuses before any write if one of them differs. Then it migrates the database, uploads the Worker
/// with the Durable Object migration, the version and an empty build, sets the cron schedules, and uploads the Worker again with the full stamp.
/// Access, the workers.dev route, the bucket and the mail routing are not touched.
#[cfg(not(target_arch = "wasm32"))]
pub fn apply_update(cf: &dyn Cloudflare, ready: &ReadyUpdate) -> Result<(), ProvisionError> {
    let api = |step: &'static str| move |error: CfError| ProvisionError::Api { step, error };
    let account_id = ready.account_id.as_str();

    // Nothing is written unless the backend is still the one check_update found.
    let settings = read_settings(cf, account_id)
        .map_err(api("reading the backend's settings"))?
        .ok_or(ProvisionError::BackendChanged)?;
    let (bindings, database_id) =
        deployed_backend(&settings).map_err(api("reading the backend's settings"))?;
    let tag = deployed_tag(cf, account_id, &settings)
        .map_err(api("reading the backend's migration tag"))?;
    if tag != ready.tag || database_id != ready.database_id {
        return Err(ProvisionError::BackendChanged);
    }
    if runs_newer(&settings, &ready.app_version) {
        return Err(ProvisionError::NewerBackend);
    }
    let ledger = read_ledger(cf, account_id, &database_id, "checking the schema")?;
    let pending: Vec<&'static str> = ledger.pending().iter().map(|(name, _)| *name).collect();
    if pending != ready.pending {
        return Err(ProvisionError::BackendChanged);
    }

    // 1. The pending migrations, on the deployed database.
    migrate(cf, account_id, &database_id, &ledger)?;

    // 2. The Worker with the Durable Object migration. The version goes on now, so an older app never offers to take a
    // half-updated backend back. The build stays empty until the schedules are set, so this app offers the update again.
    let unfinished = Stamp {
        version: ready.app_version.clone(),
        build: String::new(),
    };
    upload_worker(
        cf,
        account_id,
        &ready.bundle,
        update_bindings(update_base(&database_id, Some(&unfinished)), &bindings),
        ready.migration.clone(),
    )
    .map_err(api("uploading the backend"))?;

    // 3. The cron schedules.
    set_crons(cf, account_id).map_err(api("scheduling the backend's jobs"))?;

    // 4. The Worker again, with the full stamp, once everything it vouches for has succeeded.
    let stamp = Stamp {
        version: ready.app_version.clone(),
        build: build_id(&ready.bundle),
    };
    upload_worker(
        cf,
        account_id,
        &ready.bundle,
        update_bindings(update_base(&database_id, Some(&stamp)), &bindings),
        None,
    )
    .map_err(api("setting the backend's version"))?;
    Ok(())
}

/// One sentence for each Durable Object class a migration deletes, at any depth in it.
fn deleted_class_sentences(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if key.as_str() == "deleted_classes" {
                    for class in child
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        out.push(format!(
                            "Everything stored in the Durable Object class {class} is permanently deleted."
                        ));
                    }
                }
                deleted_class_sentences(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                deleted_class_sentences(item, out);
            }
        }
        _ => {}
    }
}

/// Whether a migration has a statement that drops a table or column, deletes rows or truncates a table. Comments are
/// ignored, and the words may be spread over any whitespace.
fn is_destructive(sql: &str) -> bool {
    let code: Vec<&str> = sql
        .lines()
        .map(|line| line.split("--").next().unwrap_or(""))
        .collect();
    let words: Vec<String> = code
        .join(" ")
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !c.is_alphanumeric() && c != '_')
                .to_ascii_lowercase()
        })
        .collect();
    words.windows(2).any(|pair| {
        (pair[0] == "drop" && (pair[1] == "table" || pair[1] == "column"))
            || (pair[0] == "delete" && pair[1] == "from")
    }) || words.iter().any(|word| word == "truncate")
}

/// What the Worker is deployed with: its migration tag, and the mail values in its plain-text bindings. Every field is None
/// when the Worker does not exist yet, or does not have it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default, PartialEq)]
struct Deployed {
    migration_tag: Option<String>,
    sending_enabled: Option<bool>,
    mail_domains: Option<Vec<String>>,
}

/// Reads what the Worker is deployed with, for setup.
#[cfg(not(target_arch = "wasm32"))]
fn deployed_settings(cf: &dyn Cloudflare, account_id: &str) -> Result<Deployed, CfError> {
    let Some(result) = read_settings(cf, account_id)? else {
        return Ok(Deployed::default());
    };
    Ok(Deployed {
        migration_tag: deployed_tag(cf, account_id, &result)?,
        sending_enabled: binding_text(&result, "SENDING_ENABLED").map(|t| t == "true"),
        mail_domains: binding_text(&result, "DOMAINS").map(|t| {
            t.split(',')
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map(str::to_owned)
                .collect()
        }),
    })
}

/// The Worker's settings, the `result` of `GET .../settings`. None when the Worker does not exist.
fn read_settings(cf: &dyn Cloudflare, account_id: &str) -> Result<Option<Value>, CfError> {
    match cf.call(
        CfMethod::Get,
        &account(account_id, &format!("/workers/scripts/{NAME}/settings")),
        Body::None,
    ) {
        Ok(answer) => Ok(Some(answer.get("result").cloned().unwrap_or(Value::Null))),
        Err(CfError::Api { status: 404, .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The migration tag an existing Worker is deployed at (None when it has none). Only the scripts list is documented to
/// carry it. A Worker with Durable Objects but no tag is an error: treated as new, it would hide what a migration deletes.
fn deployed_tag(
    cf: &dyn Cloudflare,
    account_id: &str,
    settings: &Value,
) -> Result<Option<String>, CfError> {
    let list = cf.call(
        CfMethod::Get,
        &account(account_id, "/workers/scripts"),
        Body::None,
    )?;
    let script = list
        .get("result")
        .and_then(Value::as_array)
        .and_then(|scripts| scripts.iter().find(|script| script["id"] == NAME))
        .ok_or_else(|| CfError::Shape("the backend is not in the list of Workers".to_owned()))?;
    let tag = script
        .get("migration_tag")
        .and_then(Value::as_str)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned);
    let has_objects = settings
        .get("bindings")
        .and_then(Value::as_array)
        .is_some_and(|list| list.iter().any(|b| b["type"] == "durable_object_namespace"));
    if tag.is_none() && has_objects {
        return Err(CfError::Shape(
            "the backend has Durable Objects but no migration tag".to_owned(),
        ));
    }
    Ok(tag)
}

/// The bindings of a deployed Worker, and the id of its D1 database. An update keeps these values, so a missing one is an
/// error: the update would otherwise drop it, or lock the owner out.
fn deployed_backend(result: &Value) -> Result<(Vec<Value>, String), CfError> {
    let bindings = result
        .get("bindings")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| {
            CfError::Shape(
                "the backend's settings have no bindings, so nothing can be kept".to_owned(),
            )
        })?;
    let database_id = bindings
        .iter()
        .find(|b| b["name"] == "DB" && b["type"] == "d1")
        .and_then(|b| b.get("id").or_else(|| b.get("database_id")))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            CfError::Shape("the backend has no D1 database binding with an id".to_owned())
        })?;
    if !bindings.iter().any(|b| b["name"] == "PERSONAL_OWNER_ID") {
        return Err(CfError::Shape(
            "the backend has no PERSONAL_OWNER_ID binding".to_owned(),
        ));
    }
    // The update copies these two. A blank or differently typed one would upload an empty value and refuse every sign-in.
    for name in ["POLICY_AUD", "TEAM_DOMAIN"] {
        let has_value = bindings.iter().any(|b| {
            b["name"] == name
                && b["type"] == "plain_text"
                && b["text"].as_str().is_some_and(|text| !text.is_empty())
        });
        if !has_value {
            return Err(CfError::Shape(format!("the backend has no {name} value")));
        }
    }
    Ok((bindings, database_id))
}

/// The text of the binding called `name` in a Worker's settings, if it has one.
fn binding_text(result: &Value, name: &str) -> Option<String> {
    result
        .get("bindings")
        .and_then(Value::as_array)?
        .iter()
        .find(|b| b.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|b| b.get("text"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// The plan with each mail value it leaves out (None) filled in: from the deployed Worker when it has one, otherwise off
/// (false, and no domains). A value the plan gives is kept as it is.
#[cfg(not(target_arch = "wasm32"))]
fn with_deployed_mail(plan: &Plan, deployed: &Deployed) -> Plan {
    Plan {
        sending_enabled: Some(
            plan.sending_enabled
                .or(deployed.sending_enabled)
                .unwrap_or(false),
        ),
        mail_domains: Some(
            plan.mail_domains
                .clone()
                .or_else(|| deployed.mail_domains.clone())
                .unwrap_or_default(),
        ),
        ..plan.clone()
    }
}

/// Whether the account already has an R2 bucket with this name.
#[cfg(not(target_arch = "wasm32"))]
fn has_bucket(answer: &Value, name: &str) -> bool {
    answer
        .get("result")
        .and_then(|r| r.get("buckets"))
        .and_then(Value::as_array)
        .is_some_and(|buckets| {
            buckets
                .iter()
                .any(|b| b.get("name").and_then(Value::as_str) == Some(name))
        })
}

/// The audience of the Access application for this address, if one exists.
fn find_access_app(
    cf: &dyn Cloudflare,
    account_id: &str,
    host: &str,
) -> Result<Option<String>, CfError> {
    let list = cf.call(
        CfMethod::Get,
        &account(account_id, "/access/apps"),
        Body::None,
    )?;
    let apps = list
        .get("result")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(apps
        .iter()
        .find(|app| app.get("domain").and_then(Value::as_str) == Some(host))
        .and_then(|app| app.get("aud"))
        .and_then(Value::as_str)
        .map(str::to_owned))
}

/// The id of the item named `name` in a list endpoint, if there is one.
#[cfg(not(target_arch = "wasm32"))]
fn find_by_name(cf: &dyn Cloudflare, path: &str, name: &str) -> Result<Option<String>, CfError> {
    let list = cf.call(CfMethod::Get, path, Body::None)?;
    let items = list
        .get("result")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(items
        .iter()
        .find(|item| item.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|item| item.get("uuid").or_else(|| item.get("id")))
        .and_then(Value::as_str)
        .map(str::to_owned))
}

/// Reads a string from `result` (or from the answer itself) at the given path.
fn string_at(answer: &Value, path: &[&str]) -> Result<String, CfError> {
    let mut node = answer.get("result").unwrap_or(answer);
    for key in path {
        node = node
            .get(*key)
            .ok_or_else(|| CfError::Shape(format!("no {key} in the answer")))?;
    }
    node.as_str()
        .map(str::to_owned)
        .ok_or_else(|| CfError::Shape(format!("{} is not text", path.join("."))))
}

/// The number in the first row of a `count(*)` query, or 0 when the answer is empty.
fn row_count(answer: &Value) -> u64 {
    answer
        .get("result")
        .and_then(Value::as_array)
        .and_then(|sets| sets.first())
        .and_then(|set| set.get("results"))
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .and_then(|row| row.get("n"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// The `multipart/form-data` body of a Worker upload: the metadata part, then the module. Returns the boundary too.
pub fn multipart_body(metadata: &Value, module: &[u8]) -> (String, Vec<u8>) {
    let boundary = "rimelight-personal-upload".to_owned();
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"metadata\"\r\nContent-Type: application/json\r\n\r\n");
    body.extend_from_slice(metadata.to_string().as_bytes());
    body.extend_from_slice(format!("\r\n--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"{MODULE_NAME}\"; filename=\"{MODULE_NAME}\"\r\nContent-Type: application/javascript+module\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(module);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A fake account: answers each call from a script and records what was asked.
    struct Fake {
        calls: RefCell<Vec<(CfMethod, String)>>,
        org: Option<&'static str>,
        subdomain: &'static str,
        schema_empty: bool,
        bucket_exists: bool,
        worker_exists: bool,
        db_exists: bool,
        /// The audience of an Access application already on the host, if any.
        existing_app_aud: Option<&'static str>,
        /// Migrations already recorded in the ledger.
        applied_names: Vec<&'static str>,
        /// Whether the ledger table exists, even with no rows.
        has_ledger: bool,
        /// Every statement that is not a read, in order. The ledger's own CREATE TABLE is included.
        statements: RefCell<Vec<String>>,
        /// The body of each schedules call, in order.
        schedules: RefCell<Vec<Value>>,
        /// Whether the schedules call fails.
        fail_schedules: bool,
        /// Whether the account has a zone for the mail domain asked about.
        zone_exists: bool,
        /// The body of each catch-all routing rule sent, in order.
        routing_bodies: RefCell<Vec<Value>>,
        /// The zone's Email Routing as the fake holds it: (enabled, status). None is a 404, never set up.
        routing: RefCell<Option<(bool, String)>>,
        /// The status the routing reports once the DNS call has turned it on.
        status_once_on: &'static str,
        /// Whether reading the routing is refused, as with a missing permission.
        routing_refused: bool,
        /// The error code the DNS call answers with, when it fails.
        enable_error: Option<u64>,
        /// The MX record contents of each domain, as (domain, content).
        mx_records: Vec<(&'static str, &'static str)>,
        /// The catch-all rule as it stands. None is a 404, never set up.
        catch_all: RefCell<Option<Value>>,
        /// The migration tag the existing Worker is deployed at, if any.
        migration_tag: Option<&'static str>,
        /// The metadata of each Worker upload, in order.
        uploads: RefCell<Vec<Value>>,
        /// The bindings the existing Worker is deployed with (its settings list), if any.
        deployed_bindings: Vec<Value>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                calls: RefCell::new(Vec::new()),
                org: Some("team.cloudflareaccess.com"),
                subdomain: "owner",
                schema_empty: true,
                bucket_exists: false,
                worker_exists: false,
                db_exists: false,
                existing_app_aud: None,
                applied_names: Vec::new(),
                has_ledger: false,
                statements: RefCell::new(Vec::new()),
                schedules: RefCell::new(Vec::new()),
                fail_schedules: false,
                zone_exists: true,
                routing_bodies: RefCell::new(Vec::new()),
                routing: RefCell::new(None),
                status_once_on: "ready",
                routing_refused: false,
                enable_error: None,
                mx_records: Vec::new(),
                catch_all: RefCell::new(None),
                migration_tag: None,
                uploads: RefCell::new(Vec::new()),
                deployed_bindings: Vec::new(),
            }
        }
    }

    impl Cloudflare for Fake {
        fn call(&self, method: CfMethod, path: &str, body: Body) -> Result<Value, CfError> {
            self.calls
                .borrow_mut()
                .push((method.clone(), path.to_owned()));
            let answer = match (method, path) {
                (CfMethod::Put, p) if p.ends_with("/schedules") => {
                    if let Body::Json(list) = &body {
                        self.schedules.borrow_mut().push(list.clone());
                    }
                    if self.fail_schedules {
                        return Err(CfError::Api {
                            status: 500,
                            code: None,
                            message: "schedules failed".to_owned(),
                        });
                    }
                    json!({ "result": {} })
                }
                (CfMethod::Get, p) if p.ends_with("/d1/database") => {
                    let dbs = if self.db_exists {
                        json!([{ "name": NAME, "uuid": "db-1" }])
                    } else {
                        json!([])
                    };
                    json!({ "result": dbs })
                }
                (CfMethod::Post, p) if p.ends_with("/d1/database") => {
                    json!({ "result": { "uuid": "db-1" } })
                }
                (CfMethod::Post, p) if p.ends_with("/query") => {
                    let sql = match &body {
                        Body::Json(v) => v["sql"].as_str().unwrap_or("").to_owned(),
                        _ => String::new(),
                    };
                    if sql.contains("name <> ") {
                        let n = if self.schema_empty { 0 } else { 5 };
                        json!({ "result": [{ "results": [{ "n": n }] }] })
                    } else if sql.starts_with("SELECT count") {
                        let n = u64::from(self.has_ledger || !self.applied_names.is_empty());
                        json!({ "result": [{ "results": [{ "n": n }] }] })
                    } else if sql.starts_with("SELECT name") {
                        let rows: Vec<Value> = self
                            .applied_names
                            .iter()
                            .map(|name| json!({ "name": name }))
                            .collect();
                        json!({ "result": [{ "results": rows }] })
                    } else {
                        self.statements.borrow_mut().push(sql);
                        json!({ "result": [{ "results": [] }] })
                    }
                }
                (CfMethod::Post, p) if p.ends_with("/r2/buckets") => json!({ "result": {} }),
                (CfMethod::Get, p) if p.ends_with("/workers/subdomain") => {
                    json!({ "result": { "subdomain": self.subdomain } })
                }
                (CfMethod::Put, p) if p.contains("/workers/scripts/") => {
                    if let Body::WorkerUpload { metadata, module } = &body {
                        assert!(!module.is_empty(), "the bundle is uploaded");
                        assert_eq!(metadata["main_module"], MODULE_NAME);
                        self.uploads.borrow_mut().push(metadata.clone());
                    }
                    json!({ "result": {} })
                }
                (CfMethod::Post, p) if p.ends_with("/subdomain") => json!({ "result": {} }),
                (CfMethod::Get, p) if p.ends_with("/access/organizations") => match self.org {
                    Some(domain) => json!({ "result": { "auth_domain": domain } }),
                    None => json!({ "result": null }),
                },
                (CfMethod::Post, p) if p.ends_with("/access/apps") => {
                    json!({ "result": { "aud": "aud-123" } })
                }
                (CfMethod::Get, p) if p.ends_with("/r2/buckets") => {
                    let buckets = if self.bucket_exists {
                        json!([{ "name": NAME }])
                    } else {
                        json!([])
                    };
                    json!({ "result": { "buckets": buckets } })
                }
                (CfMethod::Get, p) if p.ends_with("/access/apps") => {
                    let apps = match self.existing_app_aud {
                        Some(aud) => {
                            json!([{ "domain": format!("{NAME}.owner.workers.dev"), "aud": aud }])
                        }
                        None => json!([]),
                    };
                    json!({ "result": apps })
                }
                (CfMethod::Get, p) if p.ends_with("/settings") => {
                    if !self.worker_exists {
                        return Err(CfError::Api {
                            status: 404,
                            code: Some(10007),
                            message: "not found".to_owned(),
                        });
                    }
                    json!({ "result": { "bindings": self.deployed_bindings } })
                }
                // Only the list carries the migration tag, as in Cloudflare's documentation.
                (CfMethod::Get, p) if p.ends_with("/workers/scripts") => {
                    let mut script = json!({ "id": NAME });
                    if let Some(tag) = self.migration_tag {
                        script["migration_tag"] = json!(tag);
                    }
                    json!({ "result": [script] })
                }
                (CfMethod::Get, p) if p.starts_with("/zones?name=") => {
                    let zones = if self.zone_exists {
                        let name = p.trim_start_matches("/zones?name=");
                        json!([{ "id": "zone-1", "name": name }])
                    } else {
                        json!([])
                    };
                    json!({ "result": zones })
                }
                (CfMethod::Get, "/zones/zone-1/email/routing") => {
                    if self.routing_refused {
                        return Err(CfError::Api {
                            status: 403,
                            code: Some(10000),
                            message: "missing permission".to_owned(),
                        });
                    }
                    match &*self.routing.borrow() {
                        Some((enabled, status)) => {
                            json!({ "result": { "enabled": enabled, "status": status } })
                        }
                        None => {
                            return Err(CfError::Api {
                                status: 404,
                                code: Some(10007),
                                message: "not found".to_owned(),
                            });
                        }
                    }
                }
                (CfMethod::Post, "/zones/zone-1/email/routing/dns") => {
                    if let Some(code) = self.enable_error {
                        return Err(CfError::Api {
                            status: 400,
                            code: Some(code),
                            message: "other MX records exist".to_owned(),
                        });
                    }
                    *self.routing.borrow_mut() = Some((true, self.status_once_on.to_owned()));
                    json!({ "result": {} })
                }
                (CfMethod::Get, p) if p.starts_with("/zones/zone-1/dns_records?") => {
                    let domain = p.rsplit("name=").next().unwrap_or_default();
                    let records: Vec<Value> = self
                        .mx_records
                        .iter()
                        .filter(|(d, _)| *d == domain)
                        .map(|(_, content)| json!({ "type": "MX", "content": content }))
                        .collect();
                    json!({ "result": records })
                }
                (CfMethod::Get, "/zones/zone-1/email/routing/rules/catch_all") => {
                    match self.catch_all.borrow().as_ref() {
                        Some(rule) => json!({ "result": rule }),
                        None => {
                            return Err(CfError::Api {
                                status: 404,
                                code: Some(10007),
                                message: "not found".to_owned(),
                            });
                        }
                    }
                }
                (CfMethod::Put, p) if p.ends_with("/email/routing/rules/catch_all") => {
                    if let Body::Json(rule) = &body {
                        self.routing_bodies.borrow_mut().push(rule.clone());
                        *self.catch_all.borrow_mut() = Some(rule.clone());
                    }
                    json!({ "result": {} })
                }
                other => panic!("unexpected call {other:?}"),
            };
            Ok(answer)
        }
    }

    fn plan() -> Plan {
        Plan {
            account_id: "acct".to_owned(),
            owner_email: "owner@example.com".to_owned(),
            bundle: b"export default {};".to_vec(),
            sending_enabled: Some(false),
            mail_domains: Some(Vec::new()),
            app_version: "0.1.0".to_owned(),
        }
    }

    /// The bindings of the Worker's upload `index` (0 is the first upload, before the audience exists).
    fn upload_bindings(fake: &Fake, index: usize) -> Vec<Value> {
        fake.uploads.borrow()[index]["bindings"]
            .as_array()
            .cloned()
            .expect("the upload has bindings")
    }

    /// The text of the binding called `name` in a list of bindings.
    fn text_of(bindings: &[Value], name: &str) -> String {
        bindings
            .iter()
            .find(|b| b["name"] == name)
            .and_then(|b| b["text"].as_str())
            .expect("the binding has text")
            .to_owned()
    }

    /// The binding called `name` in a list of bindings.
    fn binding_named(bindings: &[Value], name: &str) -> Value {
        bindings
            .iter()
            .find(|b| b["name"] == name)
            .cloned()
            .expect("the binding is there")
    }

    fn deployed_mail() -> Vec<Value> {
        vec![
            json!({ "type": "plain_text", "name": "SENDING_ENABLED", "text": "true" }),
            json!({ "type": "plain_text", "name": "DOMAINS", "text": "example.com,example.org" }),
        ]
    }

    fn all_names() -> Vec<&'static str> {
        MIGRATIONS.iter().map(|(name, _)| *name).collect()
    }

    /// The bindings of a Worker deployed by setup, at `version`.
    fn deployed_backend_bindings(version: &str) -> Vec<Value> {
        vec![
            json!({ "type": "d1", "name": "DB", "id": "db-1" }),
            json!({ "type": "r2_bucket", "name": "PERSONAL_BLOB", "bucket_name": NAME }),
            json!({ "type": "durable_object_namespace", "name": "INBOX", "class_name": "InboxDO" }),
            json!({ "type": "secret_text", "name": "PERSONAL_OWNER_ID" }),
            json!({ "type": "plain_text", "name": "POLICY_AUD", "text": "aud-123" }),
            json!({ "type": "plain_text", "name": "TEAM_DOMAIN", "text": "https://team.cloudflareaccess.com" }),
            json!({ "type": "plain_text", "name": "DOMAINS", "text": "example.com,example.org" }),
            json!({ "type": "plain_text", "name": "SENDING_ENABLED", "text": "true" }),
            json!({ "type": "plain_text", "name": "BACKEND_VERSION", "text": version }),
        ]
    }

    /// A deployed backend at `tag`, with the given migrations applied, reachable at the update plan's address.
    fn deployed(tag: &'static str, applied: Vec<&'static str>) -> Fake {
        Fake {
            worker_exists: true,
            schema_empty: false,
            has_ledger: true,
            applied_names: applied,
            migration_tag: Some(tag),
            existing_app_aud: Some("aud-123"),
            deployed_bindings: deployed_backend_bindings("0.1.0"),
            ..Fake::new()
        }
    }

    fn update_plan() -> UpdatePlan {
        UpdatePlan {
            account_id: "acct".to_owned(),
            bundle: b"new bundle".to_vec(),
            app_version: "0.1.0".to_owned(),
            api_base: "https://rimelight-personal.owner.workers.dev/api".to_owned(),
            access_aud: "aud-123".to_owned(),
        }
    }

    /// Whether any call so far was a write: a PUT, a PATCH, or a POST that is not a SQL query.
    fn wrote(fake: &Fake) -> bool {
        fake.calls.borrow().iter().any(|(m, p)| match m {
            CfMethod::Put | CfMethod::Patch => true,
            CfMethod::Post => !p.ends_with("/query"),
            CfMethod::Get => false,
        })
    }

    #[test]
    fn a_fresh_account_gets_the_whole_backend_and_the_audience() {
        let fake = Fake::new();
        let out = provision(&fake, &plan()).expect("provisioned");
        assert_eq!(
            out.api_base,
            "https://rimelight-personal.owner.workers.dev/api"
        );
        assert_eq!(out.access_aud, "aud-123");
        assert_eq!(out.team_domain, "https://team.cloudflareaccess.com");
        assert_eq!(out.database_id, "db-1");
        // Two Worker uploads: one before the audience exists, one after.
        let uploads = fake
            .calls
            .borrow()
            .iter()
            .filter(|(m, p)| {
                *m == CfMethod::Put && p.ends_with(&format!("/workers/scripts/{NAME}"))
            })
            .count();
        assert_eq!(uploads, 2);
    }

    #[test]
    fn new_and_existing_workers_get_the_cron_schedules() {
        for worker_exists in [false, true] {
            let fake = Fake {
                worker_exists,
                ..Fake::new()
            };
            provision(&fake, &plan()).expect("provisioned");
            assert_eq!(
                *fake.schedules.borrow(),
                [json!([
                    { "cron": "0 3 * * *" },
                    { "cron": "*/15 * * * *" },
                    { "cron": "*/5 * * * *" },
                ])]
            );
        }
    }

    #[test]
    fn the_schedules_are_put_once_between_the_uploads_and_before_the_mail_routing() {
        let fake = Fake::new();
        let plan = Plan {
            mail_domains: Some(vec!["example.com".to_owned()]),
            ..plan()
        };
        provision(&fake, &plan).expect("provisioned");
        let calls = fake.calls.borrow();
        let position = |method: CfMethod, path: &str| {
            calls
                .iter()
                .position(|(m, p)| *m == method && p.as_str() == path)
                .expect("the call is made")
        };
        let schedules = position(
            CfMethod::Put,
            &format!("/accounts/acct/workers/scripts/{NAME}/schedules"),
        );
        let first_upload = calls
            .iter()
            .position(|(m, p)| {
                *m == CfMethod::Put && p.ends_with(&format!("/workers/scripts/{NAME}"))
            })
            .expect("the first upload is made");
        let second_upload = calls
            .iter()
            .rposition(|(m, p)| {
                *m == CfMethod::Put && p.ends_with(&format!("/workers/scripts/{NAME}"))
            })
            .expect("the second upload is made");
        let routing = position(CfMethod::Post, "/zones/zone-1/email/routing/dns");
        assert!(first_upload < schedules && schedules < second_upload && second_upload < routing);
        assert_eq!(
            calls
                .iter()
                .filter(|(_, p)| p.ends_with("/schedules"))
                .count(),
            1
        );
    }

    #[test]
    fn only_the_last_upload_carries_the_stamp() {
        let fake = Fake::new();
        provision(&fake, &plan()).expect("provisioned");
        assert_eq!(fake.uploads.borrow().len(), 2);
        let first = upload_bindings(&fake, 0);
        assert!(!first.iter().any(|b| b["name"] == "BACKEND_VERSION"));
        assert!(!first.iter().any(|b| b["name"] == "BACKEND_BUILD"));
        let second = upload_bindings(&fake, 1);
        assert_eq!(text_of(&second, "BACKEND_VERSION"), "0.1.0");
        assert_eq!(
            text_of(&second, "BACKEND_BUILD"),
            build_id(b"export default {};")
        );
    }

    #[test]
    fn if_the_schedules_call_fails_no_upload_carries_the_stamp() {
        let fake = Fake {
            fail_schedules: true,
            ..Fake::new()
        };
        let err = provision(&fake, &plan()).err();
        assert!(matches!(err, Some(ProvisionError::Schedules { .. })));
        assert_eq!(
            fake.uploads.borrow().len(),
            1,
            "only the first upload happened"
        );
        assert!(
            !upload_bindings(&fake, 0)
                .iter()
                .any(|b| b["name"] == "BACKEND_VERSION")
        );
    }

    #[test]
    fn a_plan_without_mail_settings_keeps_the_deployed_ones() {
        let fake = Fake {
            worker_exists: true,
            deployed_bindings: deployed_mail(),
            ..Fake::new()
        };
        let plan = Plan {
            sending_enabled: None,
            mail_domains: None,
            ..plan()
        };
        provision(&fake, &plan).expect("provisioned");
        for index in 0..2 {
            let bindings = upload_bindings(&fake, index);
            assert_eq!(text_of(&bindings, "SENDING_ENABLED"), "true");
            assert_eq!(text_of(&bindings, "DOMAINS"), "example.com,example.org");
        }
        // The deployed domains are routed too, so a re-run keeps the mail working.
        assert_eq!(fake.routing_bodies.borrow().len(), 2);
    }

    #[test]
    fn explicit_mail_settings_win_over_the_deployed_ones() {
        let fake = Fake {
            worker_exists: true,
            deployed_bindings: deployed_mail(),
            ..Fake::new()
        };
        let plan = Plan {
            sending_enabled: Some(false),
            mail_domains: Some(vec!["example.net".to_owned()]),
            ..plan()
        };
        provision(&fake, &plan).expect("provisioned");
        let bindings = upload_bindings(&fake, 1);
        assert_eq!(text_of(&bindings, "SENDING_ENABLED"), "false");
        assert_eq!(text_of(&bindings, "DOMAINS"), "example.net");
    }

    #[test]
    fn a_fresh_account_without_mail_settings_is_off_with_no_domains() {
        let fake = Fake::new();
        let plan = Plan {
            sending_enabled: None,
            mail_domains: None,
            ..plan()
        };
        provision(&fake, &plan).expect("provisioned");
        let bindings = upload_bindings(&fake, 0);
        assert_eq!(text_of(&bindings, "SENDING_ENABLED"), "false");
        assert_eq!(text_of(&bindings, "DOMAINS"), "");
        assert!(fake.routing_bodies.borrow().is_empty());
    }

    #[test]
    fn a_database_with_every_migration_recorded_runs_no_migration_statements() {
        let fake = Fake {
            schema_empty: false,
            applied_names: all_names(),
            ..Fake::new()
        };
        provision(&fake, &plan()).expect("provisioned");
        assert!(
            fake.statements
                .borrow()
                .iter()
                .all(|s| s.starts_with("CREATE TABLE IF NOT EXISTS personal_migrations")),
            "only the ledger is prepared"
        );
    }

    #[test]
    fn a_legacy_database_records_the_first_migration_and_runs_only_the_rest() {
        // Tables from before the ledger existed, but no ledger rows.
        let fake = Fake {
            schema_empty: false,
            ..Fake::new()
        };
        provision(&fake, &plan()).expect("provisioned");
        let statements = fake.statements.borrow();
        assert!(
            statements
                .iter()
                .any(|s| s.contains("VALUES ('0000_personal_backend')")),
            "the first migration is recorded"
        );
        assert!(
            !statements
                .iter()
                .any(|s| s.contains("CREATE TABLE `habits`")),
            "the first migration is not run again"
        );
        assert!(
            statements
                .iter()
                .any(|s| s.contains("CREATE TABLE `notifications`")),
            "the notifications migration runs"
        );
    }

    #[test]
    fn a_fresh_database_runs_every_migration_in_order() {
        let fake = Fake::new();
        provision(&fake, &plan()).expect("provisioned");
        let statements = fake.statements.borrow();
        let habits = statements
            .iter()
            .position(|s| s.contains("CREATE TABLE `habits`"))
            .expect("the first migration runs");
        let notifications = statements
            .iter()
            .position(|s| s.contains("CREATE TABLE `notifications`"))
            .expect("the second migration runs");
        assert!(habits < notifications);
    }

    #[test]
    fn the_mail_migration_runs_after_the_others_and_is_recorded() {
        let fake = Fake::new();
        provision(&fake, &plan()).expect("provisioned");
        let statements = fake.statements.borrow();
        let notifications = statements
            .iter()
            .position(|s| s.contains("CREATE TABLE `notifications`"))
            .expect("the notifications migration runs");
        let mail = statements
            .iter()
            .position(|s| s.contains("CREATE TABLE `mail_inboxes`"))
            .expect("the mail migration runs");
        assert!(notifications < mail);
        assert!(
            statements
                .iter()
                .any(|s| s.contains("VALUES ('0002_mail')")),
            "the mail migration is recorded"
        );
    }

    #[test]
    fn an_existing_instance_is_reused_not_created_again() {
        let fake = Fake {
            schema_empty: false,
            bucket_exists: true,
            worker_exists: true,
            db_exists: true,
            existing_app_aud: Some("aud-existing"),
            migration_tag: Some("v2"),
            ..Fake::new()
        };
        let out = provision(&fake, &plan()).expect("provisioned");
        assert_eq!(out.access_aud, "aud-existing");
        let calls = fake.calls.borrow();
        assert!(
            !calls
                .iter()
                .any(|(m, p)| *m == CfMethod::Post && p.ends_with("/r2/buckets")),
            "no new bucket"
        );
        assert!(
            !calls
                .iter()
                .any(|(m, p)| *m == CfMethod::Post && p.ends_with("/access/apps")),
            "no new Access app"
        );
        assert!(
            !calls
                .iter()
                .any(|(m, p)| *m == CfMethod::Post && p.ends_with("/d1/database")),
            "no new database"
        );
    }

    #[test]
    fn a_missing_team_stops_with_the_dashboard_step() {
        let fake = Fake {
            org: None,
            ..Fake::new()
        };
        assert_eq!(
            provision(&fake, &plan()),
            Err(ProvisionError::NoAccessOrganisation)
        );
    }

    #[test]
    fn statements_split_on_drizzle_breakpoints() {
        let parts = split_statements(
            "-- note\nCREATE TABLE a (id int);\n--> statement-breakpoint\n-- only a comment\n",
        );
        assert_eq!(parts, vec!["-- note\nCREATE TABLE a (id int);".to_owned()]);
    }

    #[test]
    fn bindings_carry_the_owner_as_a_secret_and_the_audience() {
        let value = bindings(&plan(), "db-1", "aud-123", "https://team.example", None);
        let list = value.as_array().unwrap();
        let by_name = |name: &str| list.iter().find(|b| b["name"] == name).cloned().unwrap();
        assert_eq!(by_name("PERSONAL_OWNER_ID")["type"], "secret_text");
        assert_eq!(by_name("PERSONAL_OWNER_ID")["text"], "owner@example.com");
        assert_eq!(by_name("POLICY_AUD")["text"], "aud-123");
        assert_eq!(by_name("DB")["id"], "db-1");
        assert!(!list.iter().any(|b| b["name"] == "BACKEND_VERSION"));
    }

    #[test]
    fn bindings_carry_the_mail_classes_blob_and_sending_flag() {
        let plan = Plan {
            sending_enabled: Some(true),
            mail_domains: Some(vec!["example.com".to_owned()]),
            ..plan()
        };
        let value = bindings(&plan, "db-1", "aud-123", "https://team.example", None);
        let list = value.as_array().unwrap();
        let names: Vec<&str> = list.iter().filter_map(|b| b["name"].as_str()).collect();
        for name in [
            "INBOX",
            "MAIL_EVENTS",
            "MAIL_BLOB",
            "SENDING_ENABLED",
            "EMAIL",
        ] {
            assert!(names.contains(&name), "{name} is bound");
        }
        assert!(!names.contains(&"MAILBOX"), "no MAILBOX binding");
        assert!(
            !names.contains(&"EMAIL_ADDRESSES"),
            "no EMAIL_ADDRESSES binding"
        );
        let by_name = |name: &str| list.iter().find(|b| b["name"] == name).cloned().unwrap();
        assert_eq!(by_name("INBOX")["class_name"], "InboxDO");
        assert_eq!(by_name("MAIL_EVENTS")["class_name"], "MailEventsDO");
        assert_eq!(by_name("MAIL_BLOB")["bucket_name"], NAME);
        assert_eq!(by_name("SENDING_ENABLED")["text"], "true");
        assert_eq!(by_name("DOMAINS")["text"], "example.com");
    }

    #[test]
    fn a_stamp_adds_the_version_and_build_bindings() {
        let stamp = Stamp {
            version: "0.2.0".to_owned(),
            build: "abc".to_owned(),
        };
        let value = bindings(&plan(), "db-1", "aud", "team", Some(&stamp));
        let list = value.as_array().unwrap();
        assert_eq!(binding_named(list, "BACKEND_VERSION")["text"], "0.2.0");
        assert_eq!(binding_named(list, "BACKEND_BUILD")["text"], "abc");
    }

    #[test]
    fn metadata_declares_both_classes_and_carries_only_the_given_migration() {
        let without = worker_metadata(json!([]), None);
        assert!(without.get("migrations").is_none());
        assert!(without["exports"].get("InboxDO").is_some());
        assert!(without["exports"].get("MailEventsDO").is_some());
        assert!(without["exports"].get("MailboxDO").is_none());
        let with = worker_metadata(json!([]), Some(json!({ "new_tag": "v3" })));
        assert_eq!(with["migrations"]["new_tag"], "v3");
    }

    #[test]
    fn the_migration_depends_on_the_deployed_tag() {
        assert_eq!(
            migration_metadata(None),
            Ok(Some(json!({
                "new_tag": "v3",
                "new_sqlite_classes": ["InboxDO", "MailEventsDO", "CanvasRoom"],
            })))
        );
        assert_eq!(
            migration_metadata(Some("v1")),
            Ok(Some(json!({
                "old_tag": "v1",
                "new_tag": "v3",
                "steps": [
                    { "deleted_classes": ["MailboxDO"] },
                    { "new_sqlite_classes": ["InboxDO", "MailEventsDO", "CanvasRoom"] },
                ],
            })))
        );
        assert_eq!(
            migration_metadata(Some("v2")),
            Ok(Some(json!({
                "old_tag": "v2",
                "new_tag": "v3",
                "steps": [
                    { "new_sqlite_classes": ["CanvasRoom"] },
                ],
            })))
        );
        assert_eq!(migration_metadata(Some("v3")), Ok(None));
        assert!(migration_metadata(Some("v9")).is_err());
    }

    #[test]
    fn a_new_worker_is_created_with_the_mail_and_canvas_classes() {
        let fake = Fake::new();
        provision(&fake, &plan()).expect("provisioned");
        let uploads = fake.uploads.borrow();
        assert_eq!(
            uploads[0]["migrations"],
            json!({ "new_tag": "v3", "new_sqlite_classes": ["InboxDO", "MailEventsDO", "CanvasRoom"] })
        );
        assert!(
            uploads[1].get("migrations").is_none(),
            "the second upload is an update"
        );
    }

    #[test]
    fn a_v1_worker_deletes_mailbox_and_creates_the_mail_classes() {
        let fake = Fake {
            worker_exists: true,
            migration_tag: Some("v1"),
            ..Fake::new()
        };
        provision(&fake, &plan()).expect("provisioned");
        let uploads = fake.uploads.borrow();
        assert_eq!(
            uploads[0]["migrations"],
            json!({
                "old_tag": "v1",
                "new_tag": "v3",
                "steps": [
                    { "deleted_classes": ["MailboxDO"] },
                    { "new_sqlite_classes": ["InboxDO", "MailEventsDO", "CanvasRoom"] },
                ],
            })
        );
        assert!(uploads[1].get("migrations").is_none());
    }

    #[test]
    fn a_v2_worker_gets_the_canvas_class_and_nothing_else() {
        let fake = Fake {
            worker_exists: true,
            migration_tag: Some("v2"),
            ..Fake::new()
        };
        provision(&fake, &plan()).expect("provisioned");
        let uploads = fake.uploads.borrow();
        assert_eq!(
            uploads[0]["migrations"],
            json!({
                "old_tag": "v2",
                "new_tag": "v3",
                "steps": [{ "new_sqlite_classes": ["CanvasRoom"] }],
            })
        );
        assert!(uploads[1].get("migrations").is_none());
    }

    #[test]
    fn a_v3_worker_is_uploaded_without_any_migration() {
        let fake = Fake {
            worker_exists: true,
            migration_tag: Some("v3"),
            ..Fake::new()
        };
        provision(&fake, &plan()).expect("provisioned");
        let uploads = fake.uploads.borrow();
        assert!(uploads[0].get("migrations").is_none());
        assert!(uploads[1].get("migrations").is_none());
    }

    /// A plan that routes the mail of `domains`.
    fn mail_plan(domains: &[&str]) -> Plan {
        Plan {
            mail_domains: Some(domains.iter().map(|d| (*d).to_owned()).collect()),
            ..plan()
        }
    }

    /// The catch-all rule that sends every address to this Worker.
    fn worker_rule() -> Value {
        json!({
            "enabled": true,
            "matchers": [{ "type": "all" }],
            "actions": [{ "type": "worker", "value": [NAME] }],
        })
    }

    /// Whether any call so far changed Email Routing (a write under `/email/routing`).
    fn routing_written(fake: &Fake) -> bool {
        fake.calls.borrow().iter().any(|(m, p)| {
            p.contains("/email/routing") && matches!(m, CfMethod::Post | CfMethod::Put)
        })
    }

    #[test]
    fn a_mail_domain_is_routed_to_the_worker() {
        let fake = Fake::new();
        let out = provision(&fake, &mail_plan(&["example.com"])).expect("provisioned");
        assert!(out.mail_pending.is_empty(), "the fake reports ready");
        let calls = fake.calls.borrow();
        assert!(
            !calls
                .iter()
                .any(|(_, p)| p.ends_with("/email/routing/enable")),
            "the deprecated enable call is not used"
        );
        for (method, path) in [
            (CfMethod::Get, "/zones?name=example.com"),
            (CfMethod::Get, "/zones/zone-1/email/routing"),
            (
                CfMethod::Get,
                "/zones/zone-1/dns_records?type=MX&name=example.com",
            ),
            (CfMethod::Get, "/zones/zone-1/email/routing/rules/catch_all"),
            (CfMethod::Post, "/zones/zone-1/email/routing/dns"),
            (CfMethod::Put, "/zones/zone-1/email/routing/rules/catch_all"),
        ] {
            assert!(
                calls
                    .iter()
                    .any(|(m, p)| *m == method && p.as_str() == path),
                "{path} is called"
            );
        }
        let rules = fake.routing_bodies.borrow();
        assert_eq!(rules.len(), 1);
        assert_eq!(
            rules[0],
            json!({
                "enabled": true,
                "matchers": [{ "type": "all" }],
                "actions": [{ "type": "worker", "value": [NAME] }],
            })
        );
    }

    #[test]
    fn a_mail_domain_missing_from_the_account_stops_with_its_name() {
        let fake = Fake {
            zone_exists: false,
            ..Fake::new()
        };
        let plan = Plan {
            mail_domains: Some(vec!["example.com".to_owned()]),
            ..plan()
        };
        assert_eq!(
            provision(&fake, &plan),
            Err(ProvisionError::NoZoneForDomain {
                domain: "example.com".to_owned()
            })
        );
    }

    #[test]
    fn everything_already_set_up_makes_no_routing_writes() {
        let fake = Fake {
            routing: RefCell::new(Some((true, "ready".to_owned()))),
            catch_all: RefCell::new(Some(worker_rule())),
            ..Fake::new()
        };
        let out = provision(&fake, &mail_plan(&["example.com"])).expect("provisioned");
        assert!(out.mail_pending.is_empty());
        assert!(!routing_written(&fake), "no routing call is a write");
        assert!(fake.routing_bodies.borrow().is_empty());
    }

    #[test]
    fn a_second_domain_with_another_providers_mx_stops_before_any_write() {
        let fake = Fake {
            mx_records: vec![
                ("example.com", "route1.mx.cloudflare.net"),
                ("example.org", "mx.other-provider.net"),
            ],
            ..Fake::new()
        };
        let err = provision(&fake, &mail_plan(&["example.com", "example.org"])).err();
        assert_eq!(
            err,
            Some(ProvisionError::MailPreflight {
                domain: "example.org".to_owned(),
                problem: MX_PROBLEM.to_owned(),
            })
        );
        assert!(!wrote(&fake), "nothing is written");
        assert!(fake.statements.borrow().is_empty(), "no schema change");
        assert!(
            err.expect("refused")
                .to_string()
                .ends_with("Nothing was changed."),
            "the message says nothing was changed"
        );
    }

    #[test]
    fn a_catch_all_that_forwards_elsewhere_stops_before_any_write() {
        let fake = Fake {
            catch_all: RefCell::new(Some(json!({
                "enabled": true,
                "matchers": [{ "type": "all" }],
                "actions": [{ "type": "forward", "value": ["someone@example.net"] }],
            }))),
            ..Fake::new()
        };
        let err = provision(&fake, &mail_plan(&["example.com"])).err();
        assert!(matches!(
            err,
            Some(ProvisionError::MailPreflight { ref domain, .. }) if domain == "example.com"
        ));
        assert!(!wrote(&fake), "nothing is written");
        assert!(fake.statements.borrow().is_empty(), "no schema change");
    }

    #[test]
    fn a_disabled_or_dropping_catch_all_is_replaced() {
        let disabled = json!({
            "enabled": false,
            "matchers": [{ "type": "all" }],
            "actions": [{ "type": "forward", "value": ["someone@example.net"] }],
        });
        let dropping = json!({
            "enabled": true,
            "matchers": [{ "type": "all" }],
            "actions": [{ "type": "drop" }],
        });
        for rule in [disabled, dropping] {
            let fake = Fake {
                catch_all: RefCell::new(Some(rule)),
                ..Fake::new()
            };
            let out = provision(&fake, &mail_plan(&["example.com"])).expect("provisioned");
            assert!(out.mail_pending.is_empty());
            assert_eq!(
                fake.routing_bodies.borrow().len(),
                1,
                "the rule is replaced"
            );
        }
    }

    #[test]
    fn a_permission_error_while_checking_stops_before_any_write() {
        let fake = Fake {
            routing_refused: true,
            ..Fake::new()
        };
        let err = provision(&fake, &mail_plan(&["example.com"])).err();
        assert!(matches!(
            err,
            Some(ProvisionError::MailStep {
                ref domain,
                step: "reading the mail routing",
                error: CfError::Api { status: 403, .. },
            }) if domain == "example.com"
        ));
        assert!(!wrote(&fake), "nothing is written");
        assert!(fake.statements.borrow().is_empty(), "no schema change");
    }

    #[test]
    fn error_2008_while_turning_routing_on_names_the_domain() {
        let fake = Fake {
            enable_error: Some(2008),
            ..Fake::new()
        };
        let err = provision(&fake, &mail_plan(&["example.com"])).err();
        assert_eq!(
            err,
            Some(ProvisionError::MxConflict {
                domain: "example.com".to_owned(),
            })
        );
        assert!(
            fake.routing_bodies.borrow().is_empty(),
            "no catch-all is set"
        );
    }

    #[test]
    fn a_routing_status_that_is_not_ready_is_reported_as_pending() {
        let fake = Fake {
            status_once_on: "unconfigured",
            ..Fake::new()
        };
        let out = provision(&fake, &mail_plan(&["example.com"])).expect("provisioned");
        assert_eq!(out.mail_pending, vec!["example.com".to_owned()]);
    }

    #[test]
    fn a_refused_schedules_call_says_what_failed_and_the_free_limit() {
        let fake = Fake {
            fail_schedules: true,
            ..Fake::new()
        };
        let text = provision(&fake, &plan())
            .expect_err("the schedules are refused")
            .to_string();
        assert!(text.contains("cron schedules failed"), "{text}");
        assert!(
            text.contains("schedules failed"),
            "Cloudflare's message: {text}"
        );
        assert!(text.contains("5 cron triggers"), "the Free limit: {text}");
    }

    #[test]
    fn the_upload_names_the_module_and_carries_the_bytes() {
        let (boundary, body) =
            multipart_body(&json!({ "main_module": MODULE_NAME }), b"console.log(1)");
        let text = String::from_utf8_lossy(&body);
        assert!(text.starts_with(&format!("--{boundary}")));
        assert!(text.contains("name=\"fetch.js\""));
        assert!(text.contains("console.log(1)"));
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
    }

    #[test]
    fn version_is_newer_compares_numbers_not_text() {
        assert!(version_is_newer("0.1.10", "0.1.9"));
        assert!(!version_is_newer("0.1.9", "0.1.10"));
        assert!(!version_is_newer("0.1.9", "0.1.9"), "equal is not newer");
        assert!(version_is_newer("1.0.0", "0.9.9"));
        assert!(version_is_newer("0.2", "0.1.5"), "a missing part is 0");
        assert!(
            !version_is_newer("0.1.0-beta", "0.1.0"),
            "the suffix is ignored"
        );
    }

    #[test]
    fn build_id_follows_the_bundle_and_is_stable() {
        let a = build_id(b"one");
        assert_eq!(a, build_id(b"one"));
        assert_ne!(a, build_id(b"two"));
        assert_eq!(a.len(), 64);
        assert!(
            a.chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
        );
    }

    #[test]
    fn destructive_statements_are_found_whatever_the_spacing() {
        assert!(is_destructive("DELETE\n   FROM `x`"));
        assert!(is_destructive("alter table x\tdrop\ncolumn y"));
        assert!(is_destructive("TRUNCATE x"));
        assert!(!is_destructive(
            "CREATE TABLE a (id int) -- drop table in a comment"
        ));
    }

    #[test]
    fn update_keeps_the_deployed_values_and_inherits_the_owner() {
        let fake = deployed("v2", all_names());
        let ready = check_update(&fake, update_plan()).expect("checked");
        apply_update(&fake, &ready).expect("applied");
        assert_eq!(
            fake.uploads.borrow().len(),
            2,
            "two uploads, the stamp in the second"
        );
        for index in 0..2 {
            let bindings = upload_bindings(&fake, index);
            assert_eq!(text_of(&bindings, "DOMAINS"), "example.com,example.org");
            assert_eq!(text_of(&bindings, "SENDING_ENABLED"), "true");
            assert_eq!(text_of(&bindings, "POLICY_AUD"), "aud-123");
            assert_eq!(
                text_of(&bindings, "TEAM_DOMAIN"),
                "https://team.cloudflareaccess.com"
            );
            assert_eq!(binding_named(&bindings, "DB")["id"], "db-1");
            assert_eq!(
                binding_named(&bindings, "PERSONAL_BLOB")["bucket_name"],
                NAME
            );
            assert_eq!(
                binding_named(&bindings, "PERSONAL_OWNER_ID")["type"],
                "inherit"
            );
        }
        let first = upload_bindings(&fake, 0);
        assert_eq!(text_of(&first, "BACKEND_VERSION"), "0.1.0");
        assert_eq!(text_of(&first, "BACKEND_BUILD"), "", "not finished yet");
        let second = upload_bindings(&fake, 1);
        assert_eq!(text_of(&second, "BACKEND_VERSION"), "0.1.0");
        assert_eq!(text_of(&second, "BACKEND_BUILD"), build_id(b"new bundle"));
        let strict = fake
            .calls
            .borrow()
            .iter()
            .filter(|(m, p)| *m == CfMethod::Put && p.ends_with("?bindings_inherit=strict"))
            .count();
        assert_eq!(strict, 2, "a missing owner id fails both uploads");
    }

    #[test]
    fn an_update_that_fails_at_the_schedules_is_left_unfinished() {
        let fake = Fake {
            fail_schedules: true,
            ..deployed("v2", all_names())
        };
        let ready = check_update(&fake, update_plan()).expect("checked");
        assert!(apply_update(&fake, &ready).is_err());
        assert_eq!(fake.uploads.borrow().len(), 1);
        assert_eq!(text_of(&upload_bindings(&fake, 0), "BACKEND_BUILD"), "");
    }

    #[test]
    fn durable_objects_without_a_migration_tag_stop_the_update() {
        let fake = Fake {
            migration_tag: None,
            ..deployed("v2", all_names())
        };
        assert!(check_update(&fake, update_plan()).is_err());
        assert!(!wrote(&fake));
    }

    #[test]
    fn a_blank_sign_in_value_stops_the_update() {
        for name in ["POLICY_AUD", "TEAM_DOMAIN"] {
            let mut fake = deployed("v2", all_names());
            for binding in &mut fake.deployed_bindings {
                if binding["name"] == name {
                    binding["text"] = json!("");
                }
            }
            assert!(check_update(&fake, update_plan()).is_err());
            assert!(!wrote(&fake));
        }
    }

    #[test]
    fn apply_refuses_when_a_newer_app_updated_the_backend_meanwhile() {
        let ready = check_update(&deployed("v2", all_names()), update_plan()).expect("checked");
        let after = Fake {
            deployed_bindings: deployed_backend_bindings("0.2.0"),
            ..deployed("v2", all_names())
        };
        assert_eq!(
            apply_update(&after, &ready).err(),
            Some(ProvisionError::NewerBackend)
        );
        assert!(!wrote(&after));
        assert!(after.statements.borrow().is_empty());
    }

    #[test]
    fn a_migration_and_its_ledger_row_run_in_one_call() {
        let fake = deployed("v2", vec!["0000_personal_backend"]);
        let ready = check_update(&fake, update_plan()).expect("checked");
        apply_update(&fake, &ready).expect("applied");
        assert!(fake.statements.borrow().iter().any(|sql| {
            sql.contains("CREATE TABLE `notifications`")
                && sql.contains("VALUES ('0001_notifications')")
        }));
    }

    #[test]
    fn update_from_v1_sends_the_mailbox_deletion_once() {
        let fake = deployed("v1", all_names());
        let ready = check_update(&fake, update_plan()).expect("checked");
        assert!(
            ready
                .deletes()
                .iter()
                .any(|sentence| sentence.contains("MailboxDO"))
        );
        assert!(ready.migration.is_some());
        apply_update(&fake, &ready).expect("applied");
        let uploads = fake.uploads.borrow();
        assert_eq!(uploads[0]["migrations"]["old_tag"], "v1");
        assert!(uploads[1].get("migrations").is_none());
    }

    #[test]
    fn update_from_v2_deletes_nothing() {
        let fake = deployed("v2", all_names());
        let ready = check_update(&fake, update_plan()).expect("checked");
        assert!(ready.deletes().is_empty());
    }

    #[test]
    fn a_pending_destructive_migration_is_listed_by_name() {
        // 0001 and 0002 only create tables, so nothing is listed while 0000 is applied.
        let fake = deployed("v2", vec!["0000_personal_backend"]);
        let ready = check_update(&fake, update_plan()).expect("checked");
        assert!(ready.deletes().is_empty());
        // On a fresh database 0000 is pending, and it drops tables, so it is listed by name.
        let fresh = Fake {
            schema_empty: true,
            ..deployed("v2", vec![])
        };
        let ready = check_update(&fresh, update_plan()).expect("checked");
        assert!(
            ready
                .deletes()
                .iter()
                .any(|sentence| sentence.contains("0000_personal_backend"))
        );
    }

    #[test]
    fn check_update_makes_no_writes() {
        let fake = deployed("v1", vec!["0000_personal_backend"]);
        let ready = check_update(&fake, update_plan()).expect("checked");
        assert!(!wrote(&fake), "the check only reads");
        assert!(fake.statements.borrow().is_empty());
        assert!(fake.uploads.borrow().is_empty());
        assert!(!ready.deletes().is_empty());
    }

    #[test]
    fn a_wrong_account_makes_no_non_read_call() {
        let fake = Fake {
            subdomain: "someone-else",
            ..deployed("v2", all_names())
        };
        assert_eq!(
            check_update(&fake, update_plan()).err(),
            Some(ProvisionError::WrongBackend)
        );
        assert!(!wrote(&fake));
    }

    #[test]
    fn a_wrong_audience_makes_no_non_read_call() {
        let fake = Fake {
            existing_app_aud: Some("aud-other"),
            ..deployed("v2", all_names())
        };
        assert_eq!(
            check_update(&fake, update_plan()).err(),
            Some(ProvisionError::WrongBackend)
        );
        assert!(!wrote(&fake));
    }

    #[test]
    fn a_newer_backend_is_refused() {
        let fake = Fake {
            deployed_bindings: deployed_backend_bindings("0.2.0"),
            ..deployed("v2", all_names())
        };
        assert_eq!(
            check_update(&fake, update_plan()).err(),
            Some(ProvisionError::NewerBackend)
        );
        assert!(!wrote(&fake));
    }

    #[test]
    fn apply_refuses_when_the_tag_has_changed() {
        let before = deployed("v1", all_names());
        let ready = check_update(&before, update_plan()).expect("checked");
        let after = deployed("v2", all_names());
        assert_eq!(
            apply_update(&after, &ready).err(),
            Some(ProvisionError::BackendChanged)
        );
        assert!(after.uploads.borrow().is_empty());
        assert!(after.statements.borrow().is_empty());
    }

    #[test]
    fn apply_refuses_when_the_pending_migrations_have_changed() {
        let before = deployed("v2", vec!["0000_personal_backend"]);
        let ready = check_update(&before, update_plan()).expect("checked");
        let after = deployed("v2", all_names());
        assert_eq!(
            apply_update(&after, &ready).err(),
            Some(ProvisionError::BackendChanged)
        );
        assert!(after.uploads.borrow().is_empty());
    }

    #[test]
    fn update_bindings_drops_what_the_new_code_does_not_read() {
        let base = json!([{ "type": "plain_text", "name": "BACKEND_VERSION", "text": "0.2.0" }]);
        let deployed = vec![json!({ "type": "plain_text", "name": "OLD_FLAG", "text": "x" })];
        assert_eq!(
            update_bindings(base, &deployed),
            json!([{ "type": "plain_text", "name": "BACKEND_VERSION", "text": "0.2.0" }])
        );
    }
}
