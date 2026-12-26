//! Navigation manifest (PLAN 6.1, 6.3, 6.4; P0.20). Data only: areas, sidebar sections, pages with their routes,
//! templates, icons and owning phases, and the route parser and formatter. No UI dependency, so the backend and
//! the tests use the same data (PLAN 7.2).
//!
//! The data lives in `pages.rs`. Every route in PLAN 6.4 is one [`Page`]. `:name` segments are parameters.
//!
//! `PROJECT.md section 6.5` is generated from [`ia_doc`] by `cargo xtask docs ia`. Titles are plain English strings with no i18n
//! keys (TODO: P0.22).

pub mod ia_doc;
mod pages;
pub mod quick;
pub mod route;

use rimelight_shell::routes;

pub use pages::SITE;
pub use route::{Matched, format_route, format_view_route, parse};

/// The typed address of every page: one variant for each row of `pages.rs`, holding its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// `/home`
    Home,
    /// `/mail`
    Mail,
    /// `/calendar`
    Calendar,
    /// `/home/tasks`
    HomeTasks,
    /// `/home/notebook`
    HomeNotebook,
    /// `/home/notebook/:id`
    HomeNotebookById(String),
    /// `/home/canvases`
    HomeCanvases,
    /// `/home/canvases/:id`
    HomeCanvasesById(String),
    /// `/home/assets`
    HomeAssets,
    /// `/home/performance/metrics`
    HomePerformanceMetrics,
    /// `/home/performance/feedbacks`
    HomePerformanceFeedbacks,
    /// `/home/reviews`
    HomeReviews,
    /// `/home/time`
    HomeTime,
    /// `/people/payroll/payslips`
    PeoplePayrollPayslips,
    /// `/chat`
    Chat,
    /// `/chat/channels/:id`
    ChatChannelsById(String),
    /// `/chat/chats/:id`
    ChatChatsById(String),
    /// `/chat/rooms/:id`
    ChatRoomsById(String),
    /// `/p/:key`
    Project(String),
    /// `/p/:key/issues`
    ProjectIssues(String),
    /// `/p/:key/issues/:id`
    ProjectIssuesById(String, String),
    /// `/p/:key/canvases`
    ProjectCanvases(String),
    /// `/p/:key/canvases/:id`
    ProjectCanvasesById(String, String),
    /// `/p/:key/assets`
    ProjectAssets(String),
    /// `/p/:key/timeline`
    ProjectTimeline(String),
    /// `/p/:key/calendar`
    ProjectCalendar(String),
    /// `/p/:key/roadmap`
    ProjectRoadmap(String),
    /// `/p/:key/content`
    ProjectContent(String),
    /// `/p/:key/content/releases`
    ProjectContentReleases(String),
    /// `/p/:key/content/suggestions`
    ProjectContentSuggestions(String),
    /// `/p/:key/content/shared`
    ProjectContentShared(String),
    /// `/p/:key/content/pages/:page`
    ProjectContentPagesByPage(String, String),
    /// `/p/:key/wiki`
    ProjectWiki(String),
    /// `/p/:key/blog`
    ProjectBlog(String),
    /// `/p/:key/docs`
    ProjectDocs(String),
    /// `/p/:key/legal`
    ProjectLegal(String),
    /// `/p/:key/wiki/:page`
    ProjectWikiByPage(String, String),
    /// `/p/:key/blog/:page`
    ProjectBlogByPage(String, String),
    /// `/p/:key/docs/:page`
    ProjectDocsByPage(String, String),
    /// `/p/:key/legal/:page`
    ProjectLegalByPage(String, String),
    /// `/p/:key/goals`
    ProjectGoals(String),
    /// `/p/:key/workload`
    ProjectWorkload(String),
    /// `/p/:key/reports`
    ProjectReports(String),
    /// `/p/:key/members`
    ProjectMembers(String),
    /// `/p/:key/settings`
    ProjectSettings(String),
    /// `/p/:key/code/repos`
    ProjectCodeRepos(String),
    /// `/p/:key/code/reviews`
    ProjectCodeReviews(String),
    /// `/p/:key/code/reviews/:id`
    ProjectCodeReviewsById(String, String),
    /// `/p/:key/code/builds`
    ProjectCodeBuilds(String),
    /// `/p/:key/code/releases`
    ProjectCodeReleases(String),
    /// `/p/:key/inventory`
    ProjectInventory(String),
    /// `/company/locations`
    CompanyLocations,
    /// `/company/locations/:location`
    CompanyLocationsByLocation(String),
    /// `/company/departments`
    CompanyDepartments,
    /// `/company/teams`
    CompanyTeams,
    /// `/company/teams/:team`
    CompanyTeamsByTeam(String),
    /// `/company/teams/:team/wiki`
    CompanyTeamsByTeamWiki(String),
    /// `/company/teams/:team/wiki/:page`
    CompanyTeamsByTeamWikiByPage(String, String),
    /// `/company/departments/:dept/wiki`
    CompanyDepartmentsByDeptWiki(String),
    /// `/company/departments/:dept/wiki/:page`
    CompanyDepartmentsByDeptWikiByPage(String, String),
    /// `/company/employees`
    CompanyEmployees,
    /// `/company/employees/:user`
    CompanyEmployeesByUser(String),
    /// `/company/wiki`
    CompanyWiki,
    /// `/company/wiki/:page`
    CompanyWikiByPage(String),
    /// `/company/blog`
    CompanyBlog,
    /// `/company/blog/:page`
    CompanyBlogByPage(String),
    /// `/company/docs`
    CompanyDocs,
    /// `/company/docs/:page`
    CompanyDocsByPage(String),
    /// `/company/legal`
    CompanyLegal,
    /// `/company/legal/:page`
    CompanyLegalByPage(String),
    /// `/company/assets`
    CompanyAssets,
    /// `/company/learning`
    CompanyLearning,
    /// `/company/learning/:course`
    CompanyLearningByCourse(String),
    /// `/people`
    People,
    /// `/people/onboarding`
    PeopleOnboarding,
    /// `/people/offboarding`
    PeopleOffboarding,
    /// `/people/time-off`
    PeopleTimeOff,
    /// `/people/time-off/calendar`
    PeopleTimeOffCalendar,
    /// `/people/attendance`
    PeopleAttendance,
    /// `/people/timesheets`
    PeopleTimesheets,
    /// `/people/recruiting/jobs`
    PeopleRecruitingJobs,
    /// `/people/recruiting/candidates`
    PeopleRecruitingCandidates,
    /// `/people/recruiting/candidates/:id`
    PeopleRecruitingCandidatesById(String),
    /// `/people/recruiting/interviews`
    PeopleRecruitingInterviews,
    /// `/people/recruiting/offers`
    PeopleRecruitingOffers,
    /// `/people/payroll`
    PeoplePayroll,
    /// `/people/expenses`
    PeopleExpenses,
    /// `/people/benefits`
    PeopleBenefits,
    /// `/people/equity`
    PeopleEquity,
    /// `/people/policies`
    PeoplePolicies,
    /// `/people/settings`
    PeopleSettings,
    /// `/people/employee-records`
    PeopleEmployeeRecords,
    /// `/people/employee-records/:employee`
    PeopleEmployeeRecordsByEmployee(String),
    /// `/finance`
    Finance,
    /// `/finance/ledger/accounts`
    FinanceLedgerAccounts,
    /// `/finance/ledger/journals`
    FinanceLedgerJournals,
    /// `/finance/ledger/entries`
    FinanceLedgerEntries,
    /// `/finance/ledger/entries/:id`
    FinanceLedgerEntriesById(String),
    /// `/finance/banking/accounts`
    FinanceBankingAccounts,
    /// `/finance/banking/reconcile`
    FinanceBankingReconcile,
    /// `/finance/receivables/customers`
    FinanceReceivablesCustomers,
    /// `/finance/receivables/quotes`
    FinanceReceivablesQuotes,
    /// `/finance/receivables/invoices`
    FinanceReceivablesInvoices,
    /// `/finance/receivables/invoices/:id`
    FinanceReceivablesInvoicesById(String),
    /// `/finance/receivables/payments`
    FinanceReceivablesPayments,
    /// `/finance/payables/vendors`
    FinancePayablesVendors,
    /// `/finance/payables/requests`
    FinancePayablesRequests,
    /// `/finance/payables/orders`
    FinancePayablesOrders,
    /// `/finance/payables/bills`
    FinancePayablesBills,
    /// `/finance/payables/bills/:id`
    FinancePayablesBillsById(String),
    /// `/finance/payables/payment-runs`
    FinancePayablesPaymentRuns,
    /// `/finance/budgets`
    FinanceBudgets,
    /// `/finance/cost-centres`
    FinanceCostCentres,
    /// `/finance/assets`
    FinanceAssets,
    /// `/finance/revenue/sources`
    FinanceRevenueSources,
    /// `/finance/revenue/statements`
    FinanceRevenueStatements,
    /// `/finance/revenue/royalties`
    FinanceRevenueRoyalties,
    /// `/finance/tax`
    FinanceTax,
    /// `/finance/reports`
    FinanceReports,
    /// `/finance/close`
    FinanceClose,
    /// `/finance/settings`
    FinanceSettings,
    /// `/customers/helpdesk`
    CustomersHelpdesk,
    /// `/customers/helpdesk/tickets/:id`
    CustomersHelpdeskTicketsById(String),
    /// `/customers/helpdesk/macros`
    CustomersHelpdeskMacros,
    /// `/customers/helpdesk/slas`
    CustomersHelpdeskSlas,
    /// `/customers/helpdesk/reports`
    CustomersHelpdeskReports,
    /// `/customers/players`
    CustomersPlayers,
    /// `/customers/players/:id`
    CustomersPlayersById(String),
    /// `/customers/contacts`
    CustomersContacts,
    /// `/customers/companies`
    CustomersCompanies,
    /// `/customers/pipeline`
    CustomersPipeline,
    /// `/customers/contracts`
    CustomersContracts,
    /// `/customers/moderation/queue`
    CustomersModerationQueue,
    /// `/customers/moderation/reports`
    CustomersModerationReports,
    /// `/customers/moderation/sanctions`
    CustomersModerationSanctions,
    /// `/customers/moderation/announcements`
    CustomersModerationAnnouncements,
    /// `/customers/settings`
    CustomersSettings,
    /// `/ops/service-desk`
    OpsServiceDesk,
    /// `/ops/service-desk/catalogue`
    OpsServiceDeskCatalogue,
    /// `/ops/inventory/items`
    OpsInventoryItems,
    /// `/ops/inventory/items/:id`
    OpsInventoryItemsById(String),
    /// `/ops/inventory/stock`
    OpsInventoryStock,
    /// `/ops/inventory/locations`
    OpsInventoryLocations,
    /// `/ops/inventory/moves`
    OpsInventoryMoves,
    /// `/ops/inventory/stocktakes`
    OpsInventoryStocktakes,
    /// `/ops/devices`
    OpsDevices,
    /// `/ops/devices/:id`
    OpsDevicesById(String),
    /// `/ops/software`
    OpsSoftware,
    /// `/ops/access`
    OpsAccess,
    /// `/ops/access/requests`
    OpsAccessRequests,
    /// `/ops/approvals`
    OpsApprovals,
    /// `/ops/automations`
    OpsAutomations,
    /// `/ops/automations/runs`
    OpsAutomationsRuns,
    /// `/ops/automations/webhooks`
    OpsAutomationsWebhooks,
    /// `/analytics`
    Analytics,
    /// `/analytics/d/:id`
    AnalyticsDById(String),
    /// `/analytics/reports`
    AnalyticsReports,
    /// `/analytics/reports/:id`
    AnalyticsReportsById(String),
    /// `/analytics/sources`
    AnalyticsSources,
    /// `/admin/organisation`
    AdminOrganisation,
    /// `/admin/users`
    AdminUsers,
    /// `/admin/roles`
    AdminRoles,
    /// `/admin/policies`
    AdminPolicies,
    /// `/admin/localisation`
    AdminLocalisation,
    /// `/admin/security`
    AdminSecurity,
    /// `/admin/audit`
    AdminAudit,
    /// `/admin/compliance`
    AdminCompliance,
    /// `/admin/integrations`
    AdminIntegrations,
    /// `/admin/mail`
    AdminMail,
    /// `/admin/chat`
    AdminChat,
    /// `/admin/types-tags`
    AdminTypesTags,
    /// `/admin/content/page-types`
    AdminContentPageTypes,
    /// `/admin/content/asset-tags`
    AdminContentAssetTags,
    /// `/admin/content/asset-roles`
    AdminContentAssetRoles,
    /// `/admin/content/asset-access`
    AdminContentAssetAccess,
    /// `/admin/api`
    AdminApi,
    /// `/admin/system`
    AdminSystem,
}

/// The ten areas of the rail (PLAN 5, 6.1). Mail and Calendar sit under Home (owner direction 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Area {
    Home,
    Chat,
    Projects,
    Company,
    People,
    Finance,
    Customers,
    Operations,
    Analytics,
    Admin,
}

impl Area {
    /// The areas in rail order.
    pub const ALL: [Area; 10] = [
        Area::Home,
        Area::Chat,
        Area::Projects,
        Area::Company,
        Area::People,
        Area::Finance,
        Area::Customers,
        Area::Operations,
        Area::Analytics,
        Area::Admin,
    ];

    /// Its id in the page table, which is also how it is saved.
    pub fn id(self) -> &'static str {
        match self {
            Area::Home => "home",
            Area::Chat => "chat",
            Area::Projects => "projects",
            Area::Company => "company",
            Area::People => "people",
            Area::Finance => "finance",
            Area::Customers => "customers",
            Area::Operations => "operations",
            Area::Analytics => "analytics",
            Area::Admin => "admin",
        }
    }

    pub fn from_id(id: &str) -> Option<Area> {
        Area::ALL.into_iter().find(|area| area.id() == id)
    }

    /// Its row in the page table.
    fn entry(self) -> Option<&'static routes::Area> {
        SITE.areas.iter().find(|entry| entry.id == self.id())
    }

    /// The name shown in the rail tooltip and the sidebar header. TODO(P0.22): move to i18n keys.
    pub fn title(self) -> &'static str {
        self.entry().map_or("", |entry| entry.title)
    }

    /// The first route segment of the area's pages. Projects also owns `/p/:key`, whose first segment is `p`.
    pub fn root(self) -> &'static str {
        match self {
            Area::Home => "home",
            Area::Chat => "chat",
            Area::Projects => "projects",
            Area::Company => "company",
            Area::People => "people",
            Area::Finance => "finance",
            Area::Customers => "customers",
            Area::Operations => "ops",
            Area::Analytics => "analytics",
            Area::Admin => "admin",
        }
    }

    /// The Lucide icon name for the rail (matches `space_ui::IconName::lucide`).
    pub fn icon(self) -> &'static str {
        self.entry().map_or("", |entry| entry.icon)
    }
}

/// The templates of PLAN 6.3. Each page names one or two of them (the first is the primary template).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Template {
    Dash,
    List,
    Split,
    Board,
    Timeline,
    Cal,
    Chat,
    Doc,
    Canvas,
    Detail,
    Tree,
    Review,
    Grid,
    Form,
    Call,
}

impl Template {
    /// The PLAN 6.3 description of the template, used as the placeholder's one-line description.
    pub fn summary(self) -> &'static str {
        match self {
            Template::Dash => "Grid of stat cards, charts and short lists",
            Template::List => "Toolbar, filter bar, virtual table, bulk actions",
            Template::Split => "List on the left, detail on the right",
            Template::Board => "Columns of cards with drag and drop",
            Template::Timeline => "Rows with bars on a time axis",
            Template::Cal => "Day, week, month and agenda views",
            Template::Chat => "Message list, composer, thread side panel",
            Template::Doc => "Page tree and block document",
            Template::Canvas => "Infinite canvas with toolbar",
            Template::Detail => "Record header, tab strip, sections, activity feed",
            Template::Tree => "Hierarchy diagram",
            Template::Review => "File tree and diff view with inline comments",
            Template::Grid => "Week grid of editable cells",
            Template::Form => "Sectioned settings form",
            Template::Call => "Video tiles and call controls",
        }
    }

    /// The Lucide icon name for the template. Every page gets its icon from its primary template.
    pub fn icon(self) -> &'static str {
        match self {
            Template::Dash => "layout-dashboard",
            Template::List => "list",
            Template::Split => "columns-2",
            Template::Board => "kanban",
            Template::Timeline => "ruler",
            Template::Cal => "calendar-days",
            Template::Chat => "message-square",
            Template::Doc => "file-text",
            Template::Canvas => "pen-tool",
            Template::Detail => "panel-right",
            Template::Tree => "network",
            Template::Review => "git-pull-request",
            Template::Grid => "table",
            Template::Form => "settings",
            Template::Call => "video",
        }
    }
}

/// What a Space page has besides the shared table's columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Columns {
    /// Primary template first.
    pub templates: &'static [Template],
    /// The PLAN 12 phase that builds the page for real (1 to 13).
    pub phase: u8,
    /// The id of the page's primary action (OQ21), for example a create dialog. `None` for most pages. The dialog UI
    /// is not built yet, so every row is `None` for now.
    pub primary_action: Option<&'static str>,
    /// Command palette search aliases (OQ6): other words that find the page, for example "Builds" and "Jobs" for
    /// Pipelines. Empty for most pages. The palette matches them like the title.
    pub aliases: &'static [&'static str],
}

impl Columns {
    pub const fn new(templates: &'static [Template], phase: u8) -> Self {
        Self {
            templates,
            phase,
            primary_action: None,
            aliases: &[],
        }
    }

    /// Also found by these words in the command palette (OQ6).
    pub const fn aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }
}

/// One addressable page: one route of PLAN 6.4.
pub type Page = routes::Page<Columns>;

/// What Space reads from a row of its table.
pub trait SpacePage {
    /// The rail area it is under.
    fn rail_area(&self) -> Area;
    /// The primary template.
    fn template(&self) -> Template;
    /// The one-line description used by the placeholder: the template's PLAN 6.3 description.
    fn description(&self) -> &'static str;
    /// Stable id derived from the path: `/p/:key/issues` becomes `p.key.issues`.
    fn key(&self) -> String;
    /// True when the path's only parameter is `:key`, the project key (`/p/:key/...`, IA 2.6). Such a page is listed for
    /// the current project, with its key filled in. A page with any other parameter needs an id, so it is not listed.
    fn only_key_param(&self) -> bool;
    /// True for the HR-only pages (OQ34): People > HR records. The table has no role field, so this path match is the
    /// only marker. The UI must hide these pages from users who lack an HR role.
    fn hr_only(&self) -> bool;
}

impl SpacePage for Page {
    fn rail_area(&self) -> Area {
        self.area.and_then(Area::from_id).unwrap_or(Area::Home)
    }

    fn template(&self) -> Template {
        self.extra.templates[0]
    }

    fn description(&self) -> &'static str {
        self.template().summary()
    }

    fn key(&self) -> String {
        self.path
            .trim_matches('/')
            .split('/')
            .map(|seg| seg.trim_start_matches(':'))
            .collect::<Vec<_>>()
            .join(".")
    }

    fn only_key_param(&self) -> bool {
        self.has_params()
            && self
                .path
                .split('/')
                .filter_map(|seg| seg.strip_prefix(':'))
                .all(|name| name == "key")
    }

    fn hr_only(&self) -> bool {
        matches!(
            self.path,
            "/people/employee-records" | "/people/employee-records/:employee"
        )
    }
}

/// The status dot of a live record (OQ12). Each state has a word label, so colour is never the only cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Ok,
    Attention,
    Failed,
    Idle,
}

impl Status {
    /// The four states in display order.
    pub const ALL: [Status; 4] = [Status::Ok, Status::Attention, Status::Failed, Status::Idle];

    /// The word shown with the dot.
    pub fn label(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Attention => "Attention",
            Status::Failed => "Failed",
            Status::Idle => "Idle",
        }
    }
}

/// Every page of the app.
pub fn pages() -> &'static [Page] {
    SITE.pages
}

/// The pages of one area, in manifest order.
pub fn pages_in(area: Area) -> impl Iterator<Item = &'static Page> {
    pages().iter().filter(move |p| p.area == Some(area.id()))
}

/// The side bar headings of one area, in manifest order.
pub fn headings_in(area: Area) -> Vec<&'static str> {
    let mut headings: Vec<&'static str> = pages_in(area).filter_map(|p| p.section).collect();
    headings.dedup();
    headings
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// Parameter names used in the manifest, with a sample value each.
    const SAMPLES: [(&str, &str); 9] = [
        ("key", "grand-tale"),
        ("id", "1"),
        ("user", "1"),
        ("team", "1"),
        ("course", "1"),
        ("page", "home"),
        ("location", "1"),
        ("employee", "1"),
        ("dept", "1"),
    ];

    /// The route with every parameter filled from [`SAMPLES`], and the (name, value) pairs used.
    fn instantiate(route: &str) -> (String, Vec<(String, String)>) {
        let mut params = Vec::new();
        let concrete: Vec<String> = route
            .split('/')
            .map(|seg| match seg.strip_prefix(':') {
                Some(name) => {
                    let (_, value) = SAMPLES
                        .iter()
                        .find(|(n, _)| *n == name)
                        .unwrap_or_else(|| panic!("no sample value for :{name}"));
                    params.push((name.to_string(), value.to_string()));
                    value.to_string()
                }
                None => seg.to_string(),
            })
            .collect();
        (concrete.join("/"), params)
    }

    fn find(route: &str) -> &'static Page {
        pages()
            .iter()
            .find(|p| p.path == route)
            .expect("page exists")
    }

    #[test]
    fn every_route_is_unique() {
        let mut seen = HashSet::new();
        for page in pages() {
            assert!(seen.insert(page.path), "duplicate route {}", page.path);
        }
    }

    #[test]
    fn every_page_parses_and_round_trips() {
        for page in pages() {
            let (path, params) = instantiate(page.path);
            let matched = parse(&path)
                .unwrap_or_else(|| panic!("{path} does not parse (page {})", page.path));
            assert!(
                std::ptr::eq(matched.page, find(page.path)),
                "{path} matched {} instead of {}",
                matched.page.path,
                page.path
            );
            assert_eq!(matched.params, params, "params of {path}");
            assert_eq!(
                format_route(page.path, &matched.params),
                path,
                "round trip of {path}"
            );
        }
    }

    #[test]
    fn unknown_paths_do_not_parse() {
        assert!(parse("/nope").is_none());
        assert!(parse("/home/nope/nope/nope").is_none());
        assert!(parse("").is_none());
    }

    #[test]
    fn every_page_has_area_template_icon_and_phase() {
        for page in pages() {
            assert!(!page.title.is_empty(), "{} has no title", page.path);
            assert!(
                !page.extra.templates.is_empty(),
                "{} has no template",
                page.path
            );
            assert!(!page.icon.is_empty(), "{} has no icon", page.path);
            assert!(
                (1..=13).contains(&page.extra.phase),
                "{} phase {} out of range",
                page.path,
                page.extra.phase
            );
            let first = page
                .path
                .trim_matches('/')
                .split('/')
                .next()
                .unwrap_or_default();
            let expected = if page.rail_area() == Area::Projects && first == "p" {
                "p"
            } else {
                page.rail_area().root()
            };
            // Home also owns the Mail, Calendar and Payslip routes, which keep their existing paths (owner direction 5).
            let home_owned =
                page.rail_area() == Area::Home && ["mail", "calendar", "people"].contains(&first);
            assert!(
                first == expected || home_owned,
                "{} is not under its area {:?}",
                page.path,
                page.rail_area()
            );
        }
    }

    #[test]
    fn every_sidebar_row_has_its_own_icon() {
        let rows: Vec<&Page> = pages().iter().filter(|p| !p.has_params()).collect();
        assert!(
            rows.len() >= 100,
            "expected the sidebar rows, got {}",
            rows.len()
        );
        for page in &rows {
            assert!(!page.icon.is_empty(), "{} has no icon", page.path);
        }
        for area in Area::ALL {
            for section in headings_in(area) {
                let mut seen = HashSet::new();
                for page in rows
                    .iter()
                    .filter(|p| p.area == Some(area.id()) && p.section == Some(section))
                {
                    assert!(
                        seen.insert(page.icon),
                        "{} shares icon {} with another row in section {section}",
                        page.path,
                        page.icon,
                    );
                }
            }
        }
    }

    #[test]
    fn the_table_is_sound() {
        // Every Projects page needs the project's key, so the shared table counts no side bar row there.
        let problems: Vec<String> = SITE
            .problems()
            .into_iter()
            .filter(|problem| problem != "the area projects has no side bar row")
            .collect();
        assert_eq!(problems, Vec::<String>::new());
        assert!(
            pages()
                .iter()
                .all(|p| p.area.is_some() && p.section.is_some())
        );
    }

    #[test]
    fn all_ten_areas_are_present() {
        assert_eq!(Area::ALL.len(), 10);
        for area in Area::ALL {
            assert!(pages_in(area).count() > 0, "{area:?} has no pages");
            assert!(!headings_in(area).is_empty(), "{area:?} has no sections");
        }
    }

    #[test]
    fn page_keys_are_unique() {
        let mut seen = HashSet::new();
        for page in pages() {
            assert!(seen.insert(page.key()), "duplicate key {}", page.key());
        }
    }

    #[test]
    fn status_has_four_states_with_distinct_word_labels() {
        assert_eq!(Status::ALL.len(), 4);
        let labels: HashSet<&str> = Status::ALL.iter().map(|s| s.label()).collect();
        assert_eq!(labels.len(), 4, "labels must be distinct");
        assert!(labels.iter().all(|l| !l.is_empty()));
        assert_eq!(Status::Ok.label(), "OK");
        assert_eq!(Status::Attention.label(), "Attention");
        assert_eq!(Status::Failed.label(), "Failed");
        assert_eq!(Status::Idle.label(), "Idle");
    }

    #[test]
    fn primary_action_defaults_to_none_until_dialogs_exist() {
        // SF.3: the field exists, but no row names an action yet because the create dialog is not built.
        assert!(pages().iter().all(|p| p.extra.primary_action.is_none()));
    }

    #[test]
    fn pipelines_has_the_palette_aliases_builds_and_jobs() {
        // OQ6: the label is Pipelines and the route is unchanged; "Builds" and "Jobs" are search aliases.
        let pipelines = find("/p/:key/code/builds");
        assert_eq!(pipelines.title, "Pipelines");
        assert_eq!(pipelines.extra.aliases, &["Builds", "Jobs"]);
        let with_aliases: Vec<&str> = pages()
            .iter()
            .filter(|p| !p.extra.aliases.is_empty())
            .map(|p| p.path)
            .collect();
        assert_eq!(with_aliases, ["/p/:key/code/builds"]);
    }

    #[test]
    fn no_route_is_a_create_route() {
        // OQ16: create actions open a dialog, so no route names one.
        const CREATE_WORDS: [&str; 8] = [
            "new", "add", "create", "upload", "invite", "import", "connect", "link",
        ];
        for page in pages() {
            for seg in page.path.split('/') {
                assert!(
                    !CREATE_WORDS.contains(&seg),
                    "{} is a create route (segment {seg})",
                    page.path
                );
            }
        }
    }

    #[test]
    fn hr_only_pages_are_the_employee_records_and_nothing_else() {
        let hr: Vec<&str> = pages()
            .iter()
            .filter(|p| p.hr_only())
            .map(|p| p.path)
            .collect();
        assert_eq!(
            hr,
            [
                "/people/employee-records",
                "/people/employee-records/:employee"
            ]
        );
        for page in pages().iter().filter(|p| p.hr_only()) {
            assert_eq!(page.section, Some("HR records"), "{}", page.path);
        }
    }

    #[test]
    fn employee_records_have_their_own_icon_in_people() {
        let company = find("/company/employees").icon;
        let records = find("/people/employee-records").icon;
        assert_ne!(
            company, records,
            "HR records must not reuse Company > Employees' icon"
        );
    }

    #[test]
    fn print_counts() {
        let total = pages().len();
        println!("manifest: {total} pages, 10 areas");
        for area in Area::ALL {
            println!("  {:<11} {:>3} pages", area.title(), pages_in(area).count());
        }
        assert!(total >= 150, "expected the full PLAN 6.4 list, got {total}");
    }
}

impl Route {
    /// The key of the project this page belongs to, for the pages under `/p/:key`.
    pub fn project_key(&self) -> Option<&str> {
        match self {
            Self::Project(key)
            | Self::ProjectIssues(key)
            | Self::ProjectIssuesById(key, _)
            | Self::ProjectCanvases(key)
            | Self::ProjectCanvasesById(key, _)
            | Self::ProjectAssets(key)
            | Self::ProjectTimeline(key)
            | Self::ProjectCalendar(key)
            | Self::ProjectRoadmap(key)
            | Self::ProjectContent(key)
            | Self::ProjectContentReleases(key)
            | Self::ProjectContentSuggestions(key)
            | Self::ProjectContentShared(key)
            | Self::ProjectContentPagesByPage(key, _)
            | Self::ProjectWiki(key)
            | Self::ProjectBlog(key)
            | Self::ProjectDocs(key)
            | Self::ProjectLegal(key)
            | Self::ProjectWikiByPage(key, _)
            | Self::ProjectBlogByPage(key, _)
            | Self::ProjectDocsByPage(key, _)
            | Self::ProjectLegalByPage(key, _)
            | Self::ProjectGoals(key)
            | Self::ProjectWorkload(key)
            | Self::ProjectReports(key)
            | Self::ProjectMembers(key)
            | Self::ProjectSettings(key)
            | Self::ProjectCodeRepos(key)
            | Self::ProjectCodeReviews(key)
            | Self::ProjectCodeReviewsById(key, _)
            | Self::ProjectCodeBuilds(key)
            | Self::ProjectCodeReleases(key)
            | Self::ProjectInventory(key) => Some(key),
            _ => None,
        }
    }
}

#[cfg(test)]
mod route_tests {
    use super::{Route, SITE};

    #[test]
    fn every_row_reads_back_as_its_route() {
        for page in SITE.pages {
            let path: Vec<_> = page
                .path
                .split('/')
                .map(|part| {
                    if part.starts_with([':', '*']) {
                        "7"
                    } else {
                        part
                    }
                })
                .collect();
            let path = path.join("/");
            assert_eq!(Route::parse(&path).map(|r| r.path()), Some(path));
        }
    }
}
