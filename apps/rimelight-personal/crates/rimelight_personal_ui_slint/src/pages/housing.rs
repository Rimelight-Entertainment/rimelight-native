//! Glue between the Housing controller (`rimelight_personal_feature_housing`) and the shell's `HousingRoute`.
//!
//! The controller answers on a worker thread and reports each change through `notify`, which posts the view to the
//! event loop. A section delete is a row delete: the section's id (`cat:<id>` or `store:<id>`) goes to the controller,
//! which asks for confirmation first.

use std::sync::Arc;

use rimelight_personal_feature_housing::{
    FormView, HousingApi, HousingController, HousingTab, HousingView,
};
use slint::{ComponentHandle as _, ModelRc, SharedString, VecModel};

use crate::AppWindow;
use crate::generated::{
    CalendarGridDay, HousingChip, HousingField, HousingRow, HousingSection, HousingStat,
    HousingState, SelectItem, TableDataRow,
};

pub struct Housing {
    controller: HousingController,
}

impl Housing {
    /// Connects `ui` to a controller that calls `api`. Nothing is fetched until [`Housing::activate`].
    pub fn new(ui: &AppWindow, api: Arc<dyn HousingApi>) -> Self {
        let weak = ui.as_weak();
        let controller = HousingController::new(api, move |view: HousingView| {
            let _ = weak.upgrade_in_event_loop(move |ui| show_view(&ui, &view));
        });
        wire(ui, &controller);
        Self { controller }
    }

    /// The shell calls this when a Housing route is shown: the tab is the route's segment after `/housing` (pets for
    /// `/housing` itself), then the data is fetched.
    pub fn activate(&self, route: &str) {
        let key = route
            .strip_prefix("/housing")
            .unwrap_or_default()
            .trim_start_matches('/');
        self.controller
            .set_tab(HousingTab::from_key(key).unwrap_or_default());
        self.controller.refresh();
    }
}

fn show_view(ui: &AppWindow, view: &HousingView) {
    let state = ui.global::<HousingState>();
    state.set_tab(view.tab.key().into());
    state.set_loading(view.loading);
    state.set_error(view.error.clone().unwrap_or_default().into());
    state.set_search(view.search.as_str().into());

    let stats: Vec<HousingStat> = view
        .stats
        .iter()
        .map(|s| HousingStat {
            label: s.label.as_str().into(),
            value: s.value.as_str().into(),
        })
        .collect();
    state.set_stats(ModelRc::new(VecModel::from(stats)));

    let chips: Vec<HousingChip> = view
        .chips
        .iter()
        .map(|c| HousingChip {
            group: c.group.as_str().into(),
            value: c.value.as_str().into(),
            label: c.label.as_str().into(),
            selected: c.selected,
        })
        .collect();
    state.set_chips(ModelRc::new(VecModel::from(chips)));

    let sections: Vec<HousingSection> = view
        .sections
        .iter()
        .map(|section| {
            let rows: Vec<HousingRow> = section
                .rows
                .iter()
                .map(|r| HousingRow {
                    id: r.id.as_str().into(),
                    title: r.title.as_str().into(),
                    subtitle: r.subtitle.as_str().into(),
                    value: r.value.as_str().into(),
                    note: r.note.as_str().into(),
                    primary_label: r.primary_label.as_str().into(),
                    secondary_label: r.secondary_label.as_str().into(),
                    can_edit: r.can_edit,
                    can_delete: r.can_delete,
                })
                .collect();
            // The table's rows, in the same order: the item, its details (subtitle, then note) and the value.
            // A row's id is its index in `rows`: the table reports the index back, and the menu reads the row from it.
            let table_rows: Vec<TableDataRow> = section
                .rows
                .iter()
                .enumerate()
                .map(|(index, r)| {
                    let details = if r.note.is_empty() {
                        r.subtitle.clone()
                    } else {
                        format!("{} · {}", r.subtitle, r.note)
                    };
                    TableDataRow {
                        id: index.to_string().into(),
                        cells: ModelRc::new(VecModel::from(vec![
                            SharedString::from(r.title.as_str()),
                            SharedString::from(details),
                            SharedString::from(r.value.as_str()),
                        ])),
                        ..Default::default()
                    }
                })
                .collect();
            HousingSection {
                id: section.id.as_str().into(),
                title: section.title.as_str().into(),
                empty: section.empty.as_str().into(),
                can_delete: section.can_delete,
                rows: ModelRc::new(VecModel::from(rows)),
                table_rows: ModelRc::new(VecModel::from(table_rows)),
            }
        })
        .collect();
    state.set_sections(ModelRc::new(VecModel::from(sections)));

    state.set_form_open(view.form.is_some());
    let form = view.form.clone().unwrap_or_default();
    state.set_form_title(form.title.as_str().into());
    state.set_form_submit(form.submit_label.as_str().into());
    state.set_form_error(form.error.clone().unwrap_or_default().into());
    state.set_form_fields(ModelRc::new(VecModel::from(form_fields(&form))));
    state.set_confirm_message(view.confirm.clone().unwrap_or_default().into());
}

/// The open form's fields: a select shows its choices in the shared Select, a date shows the shared DatePicker.
fn form_fields(form: &FormView) -> Vec<HousingField> {
    form.fields
        .iter()
        .map(|f| HousingField {
            key: f.key.as_str().into(),
            label: f.label.as_str().into(),
            value: f.value.as_str().into(),
            placeholder: f.placeholder.as_str().into(),
            required: f.required,
            kind: f.kind.as_str().into(),
            options: ModelRc::new(VecModel::from(
                f.choices
                    .iter()
                    .map(|c| SelectItem {
                        value: c.value.as_str().into(),
                        label: c.label.as_str().into(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>(),
            )),
            calendar: ModelRc::new(VecModel::from(
                f.calendar
                    .iter()
                    .map(|c| CalendarGridDay {
                        day: c.day,
                        in_month: c.in_month,
                        today: c.today,
                        selected: c.selected,
                        ..Default::default()
                    })
                    .collect::<Vec<_>>(),
            )),
            calendar_title: f.calendar_title.as_str().into(),
            weekday_labels: ModelRc::new(VecModel::from(
                f.weekday_labels
                    .iter()
                    .map(|w| slint::SharedString::from(w.as_str()))
                    .collect::<Vec<_>>(),
            )),
        })
        .collect()
}

fn wire(ui: &AppWindow, controller: &HousingController) {
    let state = ui.global::<HousingState>();

    let c = controller.clone();
    state.on_refresh_requested(move || c.refresh());

    let c = controller.clone();
    state.on_search_changed(move |text| c.set_search(&text));

    let c = controller.clone();
    state.on_chip_requested(move |group, value| {
        // A "new" chip opens its form; the other chips set a filter or run a bulk action through `choose`.
        if group == "new" {
            c.open_form(&value);
        } else {
            c.choose(&group, &value);
        }
    });

    let c = controller.clone();
    state.on_field_changed(move |key, value| c.set_field(&key, &value));

    let c = controller.clone();
    state.on_date_picked(move |key, index| c.pick_date(&key, index.max(0) as usize));

    let c = controller.clone();
    state.on_date_stepped(move |key, delta| c.date_step(&key, i64::from(delta)));

    let c = controller.clone();
    state.on_submit_requested(move || {
        c.submit();
    });

    let c = controller.clone();
    state.on_cancel_requested(move || c.cancel_form());

    let c = controller.clone();
    state.on_row_primary_requested(move |id| c.primary(&id));

    let c = controller.clone();
    state.on_row_secondary_requested(move |id| c.secondary(&id));

    let c = controller.clone();
    state.on_row_edit_requested(move |id| c.edit(&id));

    let c = controller.clone();
    state.on_row_delete_requested(move |id| c.delete(&id));

    let c = controller.clone();
    state.on_section_delete_requested(move |id| c.delete(&id));

    let c = controller.clone();
    state.on_confirm_requested(move |yes| c.confirm(yes));

    let c = controller.clone();
    state.on_dismiss_error_requested(move || c.dismiss_error());
}
