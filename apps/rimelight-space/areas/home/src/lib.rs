//! Home area (S2): Home > Dashboard (`/home`). The cards that have a backend today: Assigned to me and Recent canvases. The
//! calendar, unread, timer and approvals cards come with their own slices.
//!
//! The page's plain logic is [`dashboard`] (the card states, the row mapping, the requests). The window side is the
//! [`dashboard::HomeWindow`] trait, which [`wire_home!`] implements for the generated window. The app expands the macro in its
//! own crate, where the Slint types are in scope (the same pattern as `wire_admin!`).
//!
//! The markup is in [`UI_DIR`]; the app compiles it through the `@space_area_home` library path. The page's unit tests are in
//! `dashboard.rs` (plain logic). The window tests are in space_ui's `tests/ui/home.rs`.

pub use mail_ui;
pub use rimelight_platform;
pub use space_page_kit;

pub mod dashboard;
pub mod mail;

/// The home markup: `@space_area_home/<file>.slint` (the app compiles it).
pub const UI_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

/// Expands, in the app crate, the home window glue: the [`dashboard::HomeWindow`] implementation for the generated window, and
/// the `home_glue` module of load-state and table helpers it uses.
///
/// The arguments are the generated types, in this order: the window, `PageLoadState`, `HomeState`, `TableColumn` and
/// `TableDataRow`.
#[macro_export]
macro_rules! wire_home {
    (
        $AppWindow:ident, $PageLoadState:ident, $HomeState:ident, $TableColumn:ident, $TableDataRow:ident $(,)?
    ) => {
        /// The load-state and table helpers of the home glue (expanded in the app crate).
        pub mod home_glue {
            // The generated types named by the macro arguments live in the parent module.
            #[allow(unused_imports)]
            use super::*;
            $crate::space_page_kit::load_glue!($PageLoadState);
            $crate::space_page_kit::table_glue!($TableColumn, $TableDataRow);
        }

        impl $crate::dashboard::HomeWindow for $AppWindow {
            fn show_assigned(
                &self,
                state: $crate::space_page_kit::load::LoadState,
                error: &str,
                count: &str,
                rows: &[$crate::dashboard::IssueLine],
            ) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$HomeState>(self);
                let table = home_glue::table(
                    &[
                        ("Issue", 320.0),
                        ("State", 120.0),
                        ("Priority", 120.0),
                        ("Project", 160.0),
                    ],
                    rows.iter()
                        .map(|r| {
                            (
                                r.route.clone(),
                                false,
                                vec![
                                    format!("{}  {}", r.key, r.summary),
                                    r.state.clone(),
                                    r.priority.clone(),
                                    r.project.clone(),
                                ],
                            )
                        })
                        .collect(),
                );
                g.set_assigned_state(home_glue::load_state(state));
                g.set_assigned_error(error.into());
                g.set_assigned_count(count.into());
                g.set_assigned_columns(table.columns);
                g.set_assigned_rows(table.rows);
                g.set_assigned_ids(table.ids);
            }
            fn show_canvases(
                &self,
                state: $crate::space_page_kit::load::LoadState,
                error: &str,
                rows: &[$crate::dashboard::CanvasLine],
            ) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$HomeState>(self);
                let table = home_glue::table(
                    &[("Canvas", 320.0), ("Updated", 200.0)],
                    rows.iter()
                        .map(|r| {
                            (
                                r.route.clone(),
                                false,
                                vec![r.title.clone(), r.updated.clone()],
                            )
                        })
                        .collect(),
                );
                g.set_canvases_state(home_glue::load_state(state));
                g.set_canvases_error(error.into());
                g.set_canvases_columns(table.columns);
                g.set_canvases_rows(table.rows);
                g.set_canvases_ids(table.ids);
            }
            fn on_opened(&self, f: impl Fn() + 'static) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$HomeState>(self);
                g.on_opened(move || f());
            }
            fn on_retry_assigned(&self, f: impl Fn() + 'static) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$HomeState>(self);
                g.on_retry_assigned(move || f());
            }
            fn on_retry_canvases(&self, f: impl Fn() + 'static) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$HomeState>(self);
                g.on_retry_canvases(move || f());
            }
        }
    };
}

/// Expands, in the app crate, the Mail page's window glue: the [`mail::MailWindow`] implementation for the generated window and
/// the `mail_glue` helpers (the list models and the label colours).
///
/// The arguments are the generated types, in this order: the window, `MailState`, `MailInboxRow`, `MailFolderRow`,
/// `MailThreadRow`, `MailAttachmentRow`, `MailMessageRow`, `MailComposeData`, `MailLabelRow` and `SelectItem`. The `Mail*`
/// rows and the state are the `mail_ui` markup's exports (`@mail_ui/mail.slint`).
#[macro_export]
macro_rules! wire_mail {
    (
        $AppWindow:ident, $MailState:ident, $MailInboxRow:ident, $MailFolderRow:ident, $MailThreadRow:ident,
        $MailAttachmentRow:ident, $MailMessageRow:ident, $MailComposeData:ident, $MailLabelRow:ident,
        $SelectItem:ident, $MailContactRow:ident, $MailInviteData:ident, $MailEventDraft:ident $(,)?
    ) => {
        /// Plain helpers for the mail glue (expanded in the app crate).
        pub mod mail_glue {
            /// A list as the window's model.
            pub fn model<T: Clone + 'static>(
                rows: Vec<T>,
            ) -> $crate::space_page_kit::__slint::ModelRc<T> {
                $crate::space_page_kit::__slint::ModelRc::new(
                    $crate::space_page_kit::__slint::VecModel::from(rows),
                )
            }

            /// A `#RRGGBB` label colour as the window's colour. A colour that does not parse is a neutral grey.
            pub fn color(text: &str) -> $crate::space_page_kit::__slint::Color {
                match $crate::mail::hex_rgb(text) {
                    Some((r, g, b)) => $crate::space_page_kit::__slint::Color::from_rgb_u8(r, g, b),
                    None => $crate::space_page_kit::__slint::Color::from_rgb_u8(0x80, 0x80, 0x80),
                }
            }
        }

        impl $crate::mail::MailWindow for $AppWindow {
            fn show_view(&self, view: &$crate::mail_ui::MailView, pushed: $crate::mail::Pushed) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                g.set_state(view.state.as_str().into());
                // What is selected, from the rows' flags ("" when nothing is selected). The page's Cancel schedule shows
                // only in the scheduled folder, so this is set on every update.
                g.set_selected_inbox_kind(
                    view.inboxes
                        .iter()
                        .find(|i| i.selected)
                        .map(|i| i.kind.as_str())
                        .unwrap_or("")
                        .into(),
                );
                g.set_selected_folder_id(
                    view.folders
                        .iter()
                        .find(|f| f.selected)
                        .map(|f| f.id.as_str())
                        .unwrap_or("")
                        .into(),
                );
                g.set_error(view.error.as_str().into());
                g.set_notice(view.notice.as_str().into());
                g.set_can_send(view.can_send);
                g.set_can_create(view.can_create);
                g.set_inboxes(mail_glue::model(
                    view.inboxes
                        .iter()
                        .map(|i| $MailInboxRow {
                            id: i.id.as_str().into(),
                            name: i.name.as_str().into(),
                            address: i.address.as_str().into(),
                            kind: i.kind.as_str().into(),
                            selected: i.selected,
                        })
                        .collect(),
                ));
                g.set_folders(mail_glue::model(
                    view.folders
                        .iter()
                        .map(|f| $MailFolderRow {
                            id: f.id.as_str().into(),
                            label: f.label.as_str().into(),
                            icon: f.icon.as_str().into(),
                            selected: f.selected,
                        })
                        .collect(),
                ));
                g.set_threads(mail_glue::model(
                    view.threads
                        .iter()
                        .map(|t| $MailThreadRow {
                            id: t.id.as_str().into(),
                            sender: t.sender.as_str().into(),
                            subject: t.subject.as_str().into(),
                            snippet: t.snippet.as_str().into(),
                            date: t.date.as_str().into(),
                            unread: t.unread,
                            count: t.count as i32,
                            selected: t.selected,
                        })
                        .collect(),
                ));
                g.set_threads_loading(view.threads_loading);
                g.set_has_more(view.has_more);
                if pushed.search {
                    g.set_search(view.search.as_str().into());
                }
                g.set_thread_id(view.thread_id.as_str().into());
                g.set_thread_subject(view.thread_subject.as_str().into());
                g.set_messages(mail_glue::model(
                    view.messages
                        .iter()
                        .map(|m| $MailMessageRow {
                            id: m.id.as_str().into(),
                            sender: m.sender.as_str().into(),
                            address: m.address.as_str().into(),
                            recipients: m.recipients.as_str().into(),
                            date: m.date.as_str().into(),
                            body: m.body.as_str().into(),
                            starred: m.starred,
                            delivered_to: mail_glue::model(
                                m.delivered_to.iter().map(|d| d.as_str().into()).collect(),
                            ),
                            incomplete: m.incomplete,
                            attachments: mail_glue::model(
                                m.attachments
                                    .iter()
                                    .map(|a| $MailAttachmentRow {
                                        id: a.id.as_str().into(),
                                        message_id: a.message_id.as_str().into(),
                                        name: a.name.as_str().into(),
                                        size: a.size.as_str().into(),
                                    })
                                    .collect(),
                            ),
                        })
                        .collect(),
                ));
                g.set_thread_loading(view.thread_loading);
                g.set_compose_open(view.compose_open);
                if pushed.compose {
                    g.set_compose($MailComposeData {
                        from_index: view.compose.from_index,
                        to: view.compose.to.as_str().into(),
                        cc: view.compose.cc.as_str().into(),
                        bcc: view.compose.bcc.as_str().into(),
                        subject: view.compose.subject.as_str().into(),
                        body: view.compose.body.as_str().into(),
                        error: view.compose.error.as_str().into(),
                        sending: view.compose.sending,
                    });
                }
                // The attachments are not typed text, so they are always drawn.
                g.set_compose_attachments(mail_glue::model(
                    view.compose_attachments
                        .iter()
                        .map(|a| $MailAttachmentRow {
                            id: a.id.as_str().into(),
                            message_id: a.message_id.as_str().into(),
                            name: a.name.as_str().into(),
                            size: a.size.as_str().into(),
                        })
                        .collect(),
                ));
                g.set_compose_uploading(view.compose_uploading);
                // A sender's value is "inbox_id|address", so each From choice is unique.
                g.set_sender_options(mail_glue::model(
                    view.senders
                        .iter()
                        .map(|s| $SelectItem {
                            value: format!("{}|{}", s.inbox_id, s.address).into(),
                            label: if s.name.is_empty() {
                                s.address.as_str().into()
                            } else {
                                s.name.as_str().into()
                            },
                            icon: Default::default(),
                            badge: Default::default(),
                            disabled: false,
                            group: Default::default(),
                            avatar: Default::default(),
                        })
                        .collect(),
                ));
                g.set_create_open(view.create_open);
                if pushed.create {
                    g.set_create_address(view.create_address.as_str().into());
                    g.set_create_name(view.create_name.as_str().into());
                }
                g.set_create_error(view.create_error.as_str().into());
                g.set_creating(view.creating);
                g.set_confirm_delete_open(view.confirm_delete_open);
                g.set_settings_open(view.settings_open);
                g.set_settings_error(view.settings_error.as_str().into());
                g.set_settings_saving(view.settings_saving);
                if pushed.signature {
                    g.set_signature_text(view.signature_text.as_str().into());
                }
                g.set_labels(mail_glue::model(
                    view.labels
                        .iter()
                        .map(|l| $MailLabelRow {
                            name: l.name.as_str().into(),
                            color: mail_glue::color(&l.color),
                            selected: l.selected,
                            applied: l.applied,
                        })
                        .collect(),
                ));
                g.set_blocks(mail_glue::model(
                    view.blocks
                        .iter()
                        .map(|b| b.as_str().into())
                        .collect::<Vec<$crate::space_page_kit::__slint::SharedString>>(),
                ));
                // Recipient suggestions: at most five. They are not typed text, so they are always drawn.
                g.set_suggestions(mail_glue::model(
                    view.suggestions
                        .iter()
                        .take(5)
                        .map(|c| $MailContactRow {
                            address: c.address.as_str().into(),
                            name: c.name.as_str().into(),
                            saved: c.saved,
                        })
                        .collect(),
                ));
                g.set_suggestions_field(view.suggestions_field.as_str().into());
                g.set_contacts_open(view.contacts_open);
                g.set_contacts(mail_glue::model(
                    view.contacts
                        .iter()
                        .map(|c| $MailContactRow {
                            address: c.address.as_str().into(),
                            name: c.name.as_str().into(),
                            saved: c.saved,
                        })
                        .collect(),
                ));
                if pushed.contacts_search {
                    g.set_contacts_search(view.contacts_search.as_str().into());
                }
                g.set_contacts_error(view.contacts_error.as_str().into());
                let invite = &view.invite;
                g.set_invite($MailInviteData {
                    message_id: invite.message_id.as_str().into(),
                    title: invite.title.as_str().into(),
                    when: invite.when.as_str().into(),
                    location: invite.location.as_str().into(),
                    description: invite.description.as_str().into(),
                    organizer: invite.organizer.as_str().into(),
                    attendees: invite.attendees.as_str().into(),
                    recurrence: invite.recurrence.as_str().into(),
                    status: invite.status.as_str().into(),
                    cancelled: invite.cancelled,
                    can_reply: invite.can_reply,
                    note: invite.note.as_str().into(),
                    sending: invite.sending,
                });
                g.set_event_open(view.event_open);
                if pushed.event {
                    g.set_event($MailEventDraft {
                        title: view.event.title.as_str().into(),
                        start: view.event.start.as_str().into(),
                        end: view.event.end.as_str().into(),
                        location: view.event.location.as_str().into(),
                        description: view.event.description.as_str().into(),
                        to: view.event.to.as_str().into(),
                        error: view.event.error.as_str().into(),
                        sending: view.event.sending,
                    });
                }
                g.set_promote_open(view.promote_open);
                if pushed.promote {
                    g.set_promote_address(view.promote_address.as_str().into());
                    g.set_promote_name(view.promote_name.as_str().into());
                }
                g.set_promote_error(view.promote_error.as_str().into());
                g.set_promoting(view.promoting);
            }

            fn read_event(&self) -> $crate::mail_ui::MailEventDraft {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                let e = g.get_event();
                $crate::mail_ui::MailEventDraft {
                    title: e.title.to_string(),
                    start: e.start.to_string(),
                    end: e.end.to_string(),
                    location: e.location.to_string(),
                    description: e.description.to_string(),
                    to: e.to.to_string(),
                    error: e.error.to_string(),
                    sending: e.sending,
                }
            }

            fn write_event(&self, draft: &$crate::mail_ui::MailEventDraft) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                g.set_event($MailEventDraft {
                    title: draft.title.as_str().into(),
                    start: draft.start.as_str().into(),
                    end: draft.end.as_str().into(),
                    location: draft.location.as_str().into(),
                    description: draft.description.as_str().into(),
                    to: draft.to.as_str().into(),
                    error: draft.error.as_str().into(),
                    sending: draft.sending,
                });
            }

            fn read_promote(&self) -> (String, String) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                (
                    g.get_promote_address().to_string(),
                    g.get_promote_name().to_string(),
                )
            }

            fn read_compose(&self) -> $crate::mail_ui::MailComposeData {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                let c = g.get_compose();
                $crate::mail_ui::MailComposeData {
                    from_index: c.from_index,
                    to: c.to.to_string(),
                    cc: c.cc.to_string(),
                    bcc: c.bcc.to_string(),
                    subject: c.subject.to_string(),
                    body: c.body.to_string(),
                    error: c.error.to_string(),
                    sending: c.sending,
                }
            }

            fn write_compose(&self, data: &$crate::mail_ui::MailComposeData) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                g.set_compose($MailComposeData {
                    from_index: data.from_index,
                    to: data.to.as_str().into(),
                    cc: data.cc.as_str().into(),
                    bcc: data.bcc.as_str().into(),
                    subject: data.subject.as_str().into(),
                    body: data.body.as_str().into(),
                    error: data.error.as_str().into(),
                    sending: data.sending,
                });
            }

            fn read_create(&self) -> (String, String) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                (
                    g.get_create_address().to_string(),
                    g.get_create_name().to_string(),
                )
            }

            fn show_compose_selection(&self, start: i32, end: i32) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                g.set_compose_select_start(start);
                g.set_compose_select_end(end);
            }

            fn request_compose_select(&self) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                let next = g.get_compose_select_request() + 1;
                g.set_compose_select_request(next);
            }

            fn show_notice(&self, text: &str) {
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                g.set_notice(text.into());
            }

            fn focus_window(&self) {
                // Windows only: winit brings the window forward. Other targets have no call here, so nothing happens.
                #[cfg(windows)]
                $crate::rimelight_platform::focus_window(
                    $crate::space_page_kit::__slint::ComponentHandle::window(self),
                );
                #[cfg(not(windows))]
                let _ = self;
            }

            fn navigate_to_mail(&self) {
                self.invoke_navigate_requested("/mail".into());
            }

            fn on_event(&self, f: impl Fn($crate::mail::MailEvent) + 'static) {
                use $crate::mail::MailEvent as E;
                let g =
                    $crate::space_page_kit::__slint::ComponentHandle::global::<$MailState>(self);
                let f = std::rc::Rc::new(f);
                {
                    let f = f.clone();
                    g.on_opened(move || f(E::Opened));
                }
                {
                    let f = f.clone();
                    g.on_retry(move || f(E::Retry));
                }
                {
                    let f = f.clone();
                    g.on_inbox_picked(move |id| f(E::InboxPicked(id.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_folder_picked(move |id| f(E::FolderPicked(id.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_search_changed(move |text| f(E::SearchChanged(text.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_thread_picked(move |id| f(E::ThreadPicked(id.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_thread_closed(move || f(E::ThreadClosed));
                }
                {
                    let f = f.clone();
                    g.on_thread_archived(move || f(E::ThreadArchived));
                }
                {
                    let f = f.clone();
                    g.on_thread_trashed(move || f(E::ThreadTrashed));
                }
                {
                    let f = f.clone();
                    g.on_star_toggled(move |id, starred| {
                        f(E::StarToggled(id.to_string(), starred))
                    });
                }
                {
                    let f = f.clone();
                    g.on_reply(move |all| f(E::Reply(all)));
                }
                {
                    let f = f.clone();
                    g.on_forward(move || f(E::Forward));
                }
                {
                    let f = f.clone();
                    g.on_attachment_opened(move |message, id| {
                        f(E::AttachmentOpened(message.to_string(), id.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_compose_new(move || f(E::ComposeNew));
                }
                {
                    let f = f.clone();
                    g.on_compose_closed(move || f(E::ComposeClosed));
                }
                {
                    let f = f.clone();
                    g.on_compose_send(move || f(E::ComposeSend));
                }
                {
                    let f = f.clone();
                    g.on_compose_save(move || f(E::ComposeSave));
                }
                {
                    let f = f.clone();
                    g.on_create_new(move || f(E::CreateNew));
                }
                {
                    let f = f.clone();
                    g.on_create_closed(move || f(E::CreateClosed));
                }
                {
                    let f = f.clone();
                    g.on_create_submit(move || f(E::CreateSubmit));
                }
                {
                    let f = f.clone();
                    g.on_delete_inbox(move || f(E::DeleteInbox));
                }
                {
                    let f = f.clone();
                    g.on_delete_cancelled(move || f(E::DeleteCancelled));
                }
                {
                    let f = f.clone();
                    g.on_delete_confirmed(move || f(E::DeleteConfirmed));
                }
                {
                    let f = f.clone();
                    g.on_notice_dismissed(move || f(E::NoticeDismissed));
                }
                {
                    let f = f.clone();
                    g.on_load_more(move || f(E::LoadMore));
                }
                {
                    let f = f.clone();
                    g.on_refresh(move || f(E::Refresh));
                }
                {
                    let f = f.clone();
                    g.on_compose_attach(move || f(E::ComposeAttach));
                }
                {
                    let f = f.clone();
                    g.on_compose_attachment_removed(move |id| {
                        f(E::ComposeAttachmentRemoved(id.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_compose_schedule(move |text| f(E::ComposeSchedule(text.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_compose_schedule_preset(move |preset| f(E::ComposeSchedulePreset(preset)));
                }
                {
                    let f = f.clone();
                    g.on_schedule_cancelled(move |id| f(E::ScheduleCancelled(id.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_settings_requested(move || f(E::SettingsRequested));
                }
                {
                    let f = f.clone();
                    g.on_settings_closed(move || f(E::SettingsClosed));
                }
                {
                    let f = f.clone();
                    g.on_signature_saved(move |text| f(E::SignatureSaved(text.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_label_added(move |name, color| {
                        f(E::LabelAdded(name.to_string(), color.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_label_deleted(move |name| f(E::LabelDeleted(name.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_block_added(move |pattern| f(E::BlockAdded(pattern.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_block_deleted(move |pattern| f(E::BlockDeleted(pattern.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_label_toggled(move |name| f(E::LabelToggled(name.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_label_picked(move |name| f(E::LabelPicked(name.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_compose_from_changed(move |index| f(E::ComposeFromChanged(index)));
                }
                {
                    let f = f.clone();
                    g.on_compose_format(move |kind, anchor, cursor| {
                        f(E::ComposeFormat(kind.to_string(), anchor, cursor))
                    });
                }
                // Stage 2 (contacts, invites, previews, event and promote dialogs, saving a download): each shows the notice.
                {
                    let f = f.clone();
                    g.on_contacts_requested(move || f(E::ContactsRequested));
                }
                {
                    let f = f.clone();
                    g.on_contacts_closed(move || f(E::ContactsClosed));
                }
                {
                    let f = f.clone();
                    g.on_contacts_search_changed(move |text| {
                        f(E::ContactsSearchChanged(text.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_contact_saved(move |address, name| {
                        f(E::ContactSaved(address.to_string(), name.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_contact_deleted(move |address| f(E::ContactDeleted(address.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_recipient_edited(move |field, text| {
                        f(E::RecipientEdited(field.to_string(), text.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_suggestion_picked(move |field, address| {
                        f(E::SuggestionPicked(field.to_string(), address.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_sender_saved(move |message| f(E::SenderSaved(message.to_string())));
                }
                {
                    let f = f.clone();
                    g.on_invite_replied(move |message, status| {
                        f(E::InviteReplied(message.to_string(), status.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_invite_downloaded(move |message| {
                        f(E::InviteDownloaded(message.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_event_requested(move || f(E::EventRequested));
                }
                {
                    let f = f.clone();
                    g.on_event_closed(move || f(E::EventClosed));
                }
                {
                    let f = f.clone();
                    g.on_event_sent(move || f(E::EventSent));
                }
                {
                    let f = f.clone();
                    g.on_attachment_previewed(move |_, _| f(E::NextStage));
                }
                {
                    let f = f.clone();
                    g.on_preview_closed(move || f(E::NextStage));
                }
                {
                    let f = f.clone();
                    g.on_preview_saved(move || f(E::NextStage));
                }
                {
                    let f = f.clone();
                    g.on_preview_play_toggled(move || f(E::NextStage));
                }
                {
                    let f = f.clone();
                    g.on_preview_seeked(move |_| f(E::NextStage));
                }
                {
                    let f = f.clone();
                    g.on_preview_volume_changed(move |_| f(E::NextStage));
                }
                {
                    let f = f.clone();
                    g.on_promote_requested(move |address| {
                        f(E::PromoteRequested(address.to_string()))
                    });
                }
                {
                    let f = f.clone();
                    g.on_promote_closed(move || f(E::PromoteClosed));
                }
                {
                    let f = f.clone();
                    g.on_promote_submitted(move || f(E::PromoteSubmitted));
                }
                {
                    let f = f.clone();
                    g.on_original_downloaded(move |message| {
                        f(E::OriginalDownloaded(message.to_string()))
                    });
                }
            }
        }
    };
}

/// Home > Tasks (`/home/tasks`): the shared Tasks page (`packages/tasks_ui`) over Space's API. The controller and its markup are
/// shared; the window glue is `wire_tasks!`, expanded in space_ui_slint. [`transport`] is the page's transport: the same JSON
/// as Personal's `/api/todos`, under `/v1`, through the session's [`DataSource`] (the 401 handling and the session token).
pub mod tasks {
    use std::sync::{Arc, Mutex};

    use serde_json::Value;
    use slint::ComponentHandle;
    use space_client::api::{MailCallError, Method};
    use space_client::error::ClientError;
    use space_page_kit::lock::lock;
    use space_page_kit::page_data::{DataSource, error_text};
    use tasks_ui::{TaskError, TodoTransport};

    /// The transport for the Tasks page: each request runs through the session's data source. The window is held weakly,
    /// so a closed window drops the reply, and the reply is delivered on the UI thread.
    struct SpaceTodoTransport<C: ComponentHandle + 'static> {
        source: Arc<DataSource>,
        /// The window's weak handle, behind a mutex so the transport is `Sync`.
        ui: Mutex<slint::Weak<C>>,
    }

    /// The Tasks transport for `source`, delivering its replies to `ui`.
    pub fn transport<C: ComponentHandle + 'static>(
        source: Arc<DataSource>,
        ui: slint::Weak<C>,
    ) -> Arc<dyn TodoTransport> {
        Arc::new(SpaceTodoTransport {
            source,
            ui: Mutex::new(ui),
        })
    }

    impl<C: ComponentHandle + 'static> TodoTransport for SpaceTodoTransport<C> {
        fn request(
            &self,
            method: &str,
            path: &str,
            body: Option<Value>,
            done: Box<dyn FnOnce(Result<Value, TaskError>) + Send>,
        ) {
            let Some(method) = method_of(method) else {
                done(Err(TaskError::Transport(
                    "This request is not supported.".to_owned(),
                )));
                return;
            };
            let path = path.to_string();
            let body = body.map(|value| value.to_string());
            let weak = lock(&self.ui).clone();
            self.source.fetch(
                &weak,
                move |api, token| async move {
                    Ok::<_, ClientError>(api.todos_json(&token, method, &path, body).await)
                },
                move |_ui: &C, result: Result<Result<Value, MailCallError>, ClientError>| {
                    match result {
                        Ok(inner) => done(inner.map_err(to_task_error)),
                        Err(error) => done(Err(to_task_error(MailCallError::Client(error)))),
                    }
                },
            );
        }
    }

    /// The request's method name as the HTTP method. The tasks API uses these four.
    fn method_of(name: &str) -> Option<Method> {
        match name {
            "GET" => Some(Method::Get),
            "POST" => Some(Method::Post),
            "PATCH" => Some(Method::Patch),
            "DELETE" => Some(Method::Delete),
            _ => None,
        }
    }

    /// A failed call as the page's error. The server's message is the text; a 401 is the session ending.
    fn to_task_error(error: MailCallError) -> TaskError {
        match error {
            MailCallError::Server {
                status, message, ..
            } => TaskError::Status {
                code: status,
                body: message,
            },
            MailCallError::Client(ClientError::Unauthorized) => TaskError::Status {
                code: 401,
                body: error_text(&ClientError::Unauthorized).to_string(),
            },
            MailCallError::Client(other) => TaskError::Transport(error_text(&other).to_string()),
        }
    }
}

/// Home > Notebook (`/home/notebook`, `/home/notebook/:id`): the shared Notes and Notebooks pages (`packages/notebook_ui`)
/// over Space's API. The controllers and their markup are shared; the window glue is `wire_notes!` and `wire_notebooks!`,
/// expanded in space_ui_slint. [`transport`] is the pages' transport: the same JSON as Personal's `/api/notes` and
/// `/api/notebooks`, under `/v1`, through the session's [`DataSource`] (the 401 handling and the session token).
pub mod notebook {
    use std::sync::{Arc, Mutex};

    use notebook_ui::{JsonTransport, WireError};
    use serde_json::Value;
    use slint::ComponentHandle;
    use space_client::api::{MailCallError, Method};
    use space_client::error::ClientError;
    use space_page_kit::lock::lock;
    use space_page_kit::page_data::{DataSource, error_text};

    /// The transport for the Notes and Notebooks pages: each request runs through the session's data source. The window is
    /// held weakly, so a closed window drops the reply, and the reply is delivered on the UI thread.
    struct SpaceNotebookTransport<C: ComponentHandle + 'static> {
        source: Arc<DataSource>,
        /// The window's weak handle, behind a mutex so the transport is `Sync`.
        ui: Mutex<slint::Weak<C>>,
    }

    /// The Notes and Notebooks transport for `source`, delivering its replies to `ui`. Both pages take their API over it.
    pub fn transport<C: ComponentHandle + 'static>(
        source: Arc<DataSource>,
        ui: slint::Weak<C>,
    ) -> Arc<dyn JsonTransport> {
        Arc::new(SpaceNotebookTransport {
            source,
            ui: Mutex::new(ui),
        })
    }

    impl<C: ComponentHandle + 'static> JsonTransport for SpaceNotebookTransport<C> {
        fn request(
            &self,
            method: &str,
            path: &str,
            body: Option<Value>,
            done: Box<dyn FnOnce(Result<Value, WireError>) + Send>,
        ) {
            let Some(method) = method_of(method) else {
                done(Err(WireError::Transport(
                    "This request is not supported.".to_owned(),
                )));
                return;
            };
            let path = path.to_string();
            let body = body.map(|value| value.to_string());
            let weak = lock(&self.ui).clone();
            self.source.fetch(
                &weak,
                move |api, token| async move {
                    Ok::<_, ClientError>(api.notes_json(&token, method, &path, body).await)
                },
                move |_ui: &C, result: Result<Result<Value, MailCallError>, ClientError>| {
                    match result {
                        Ok(inner) => done(inner.map_err(to_wire_error)),
                        Err(error) => done(Err(to_wire_error(MailCallError::Client(error)))),
                    }
                },
            );
        }
    }

    /// The request's method name as the HTTP method. The notes API uses these four.
    fn method_of(name: &str) -> Option<Method> {
        match name {
            "GET" => Some(Method::Get),
            "POST" => Some(Method::Post),
            "PATCH" => Some(Method::Patch),
            "DELETE" => Some(Method::Delete),
            _ => None,
        }
    }

    /// A failed call as the page's error. The server's message is the text; a 401 is the session ending.
    fn to_wire_error(error: MailCallError) -> WireError {
        match error {
            MailCallError::Server {
                status, message, ..
            } => WireError::Status {
                code: status,
                body: message,
            },
            MailCallError::Client(ClientError::Unauthorized) => WireError::Status {
                code: 401,
                body: error_text(&ClientError::Unauthorized).to_string(),
            },
            MailCallError::Client(other) => WireError::Transport(error_text(&other).to_string()),
        }
    }
}
