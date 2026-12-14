//! Glue between the shared Notebooks page (`notebook_ui`) and the Personal shell: the window glue (`wire_notebooks!`) for
//! the NotebooksState global of `ui/pages/notebooks.slint`. The transport is the Notes page's (`super::notes`).

use crate::generated::{
    AppWindow, NotebookEntryRow, NotebooksState, PageLoadState, TableColumn, TableDataRow,
};

// The Notebooks page glue: `notebooks_glue::NotebooksPage`, `show_view` and `wire`, for this window.
notebook_ui::wire_notebooks!(
    AppWindow,
    NotebooksState,
    NotebookEntryRow,
    PageLoadState,
    TableColumn,
    TableDataRow
);

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use notebook_ui::Done;
    use notebook_ui::WireError;
    use notebook_ui::notebooks::{Notebook, NotebookApi, NotebookChange, NotebookEntry};
    use slint::{ComponentHandle as _, Model as _};

    use super::*;

    /// Records the calls the page makes and answers each one at once.
    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<String>>,
    }

    impl Recorder {
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }

        fn record(&self, call: String) {
            self.calls.lock().unwrap().push(call);
        }
    }

    fn notebook(id: &str, title: &str, pinned: bool) -> Notebook {
        Notebook {
            id: id.to_owned(),
            title: title.to_owned(),
            color: "neutral".to_owned(),
            is_pinned: pinned,
            is_archived: false,
            is_trashed: false,
            created_at: None,
            updated_at: Some("2026-05-02T09:30:00Z".to_owned()),
            entry_count: 1,
        }
    }

    impl NotebookApi for Recorder {
        fn list(&self, on_done: Done<Vec<Notebook>>) {
            self.record("list".to_owned());
            on_done(Ok(vec![
                notebook("id-a", "Homelab", true),
                notebook("id-b", "Recipes", false),
            ]));
        }

        fn create(&self, title: &str, content: &str, on_done: Done<Notebook>) {
            self.record(format!("create:{title}:{content}"));
            on_done(Err(WireError::Transport("no network in tests".to_owned())));
        }

        fn update(&self, change: &NotebookChange, on_done: Done<()>) {
            self.record(format!("update:{}:pinned={:?}", change.id, change.pinned));
            on_done(Ok(()));
        }

        fn delete(&self, id: &str, on_done: Done<()>) {
            self.record(format!("delete:{id}"));
            on_done(Ok(()));
        }

        fn entries(&self, notebook_id: &str, on_done: Done<Vec<NotebookEntry>>) {
            self.record(format!("entries:{notebook_id}"));
            on_done(Ok(vec![NotebookEntry {
                id: "e1".to_owned(),
                notebook_id: notebook_id.to_owned(),
                content: "first".to_owned(),
                created_at: Some("2026-05-03T12:00:00Z".to_owned()),
                updated_at: None,
            }]));
        }

        fn add_entry(&self, notebook_id: &str, content: &str, on_done: Done<NotebookEntry>) {
            self.record(format!("add:{notebook_id}:{content}"));
            on_done(Err(WireError::Transport("no network in tests".to_owned())));
        }

        fn update_entry(
            &self,
            notebook_id: &str,
            entry_id: &str,
            content: &str,
            on_done: Done<()>,
        ) {
            self.record(format!("update_entry:{notebook_id}:{entry_id}:{content}"));
            on_done(Ok(()));
        }

        fn delete_entry(&self, notebook_id: &str, entry_id: &str, on_done: Done<()>) {
            self.record(format!("delete_entry:{notebook_id}:{entry_id}"));
            on_done(Ok(()));
        }
    }

    /// The page's callbacks drive the controller, and the controller's view is what the shell then shows. Row indexes
    /// are display order (pinned first). Run by `pages::tests::page_scenarios`, on the thread with the testing backend.
    pub(crate) fn scenario() {
        let ui = AppWindow::new().expect("create the shell");
        let api = Arc::new(Recorder::default());
        let notebooks = notebooks_glue::NotebooksPage::new(&ui, api.clone());
        ui.set_route("/notebook".into());

        // Opening the route fetches the list. The headless backend runs no event loop, so the posted view is applied here.
        notebooks.activate();
        notebooks_glue::show_view(&ui, &notebooks.controller().view());
        assert_eq!(api.calls(), ["list"]);
        assert_eq!(ui.global::<NotebooksState>().get_rows().row_count(), 2);

        // Row 1 is "Recipes" (pinned Homelab comes first). Pin toggles its flag.
        ui.global::<NotebooksState>()
            .invoke_row_action_requested(1, "pin".into());
        assert!(
            api.calls()
                .contains(&"update:id-b:pinned=Some(true)".to_owned()),
            "{:?}",
            api.calls()
        );

        // Picking row 0 opens Homelab and loads its entries.
        ui.global::<NotebooksState>().invoke_row_picked(0);
        assert!(api.calls().contains(&"entries:id-a".to_owned()));
        notebooks_glue::show_view(&ui, &notebooks.controller().view());
        assert!(ui.global::<NotebooksState>().get_thread_open());
        assert_eq!(
            ui.global::<NotebooksState>().get_thread_id().as_str(),
            "id-a"
        );

        // The add field submits: the add is sent, and the failed add keeps the draft.
        ui.global::<NotebooksState>()
            .invoke_thread_draft_add_requested("hi".into());
        assert!(
            api.calls().contains(&"add:id-a:hi".to_owned()),
            "{:?}",
            api.calls()
        );
        notebooks_glue::show_view(&ui, &notebooks.controller().view());
        assert_eq!(
            notebooks.controller().view().thread.unwrap().draft,
            "hi",
            "a failed add keeps the draft"
        );

        // An entry's edit: saving sends the update. Cancelling an edit sends nothing.
        ui.global::<NotebooksState>()
            .invoke_start_edit_requested("e1".into());
        notebooks_glue::show_view(&ui, &notebooks.controller().view());
        assert!(notebooks.controller().view().thread.unwrap().entries[0].editing);
        ui.global::<NotebooksState>().invoke_edit_cancel_requested();
        assert!(
            !notebooks.controller().view().thread.unwrap().entries[0].editing,
            "cancel ends the edit"
        );
        assert!(
            !api.calls().iter().any(|c| c.starts_with("update_entry")),
            "a cancelled edit saves nothing"
        );

        // New Notebook: the form opens; submitting with no fields is refused, so nothing is sent.
        notebooks.controller().close_thread();
        ui.global::<NotebooksState>().invoke_new_requested();
        notebooks_glue::show_view(&ui, &notebooks.controller().view());
        assert!(ui.global::<NotebooksState>().get_create_open());
        ui.global::<NotebooksState>().invoke_create_requested();
        assert!(
            !api.calls().iter().any(|call| call.starts_with("create:")),
            "{:?}",
            api.calls()
        );
    }
}
