//! Plain rules of the Form component (spec `Form`). A form's submit carries the values of its named controls. Slint cannot walk
//! the controls under a container, so each named control registers its name and current value here (`set_field`), and a
//! control that is removed or renamed clears its old entry (`clear_field`). `wire_ui!` exposes `values` as the `FormValues`
//! global's `collect` callback. Each window's UI runs on one thread, so the registry is thread-local.

use std::cell::RefCell;

thread_local! {
    // The named controls, in the order they registered.
    static FIELDS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// Records the current value of the control `name`. A later call for the same name replaces its value and keeps its place.
pub fn set_field(name: &str, value: &str) {
    FIELDS.with(|fields| {
        let mut fields = fields.borrow_mut();
        match fields.iter_mut().find(|(field, _)| field == name) {
            Some(entry) => entry.1 = value.to_string(),
            None => fields.push((name.to_string(), value.to_string())),
        }
    });
}

/// Replaces every entry of `name` with `values`, one entry per value, in order (a control with several values, as
/// `FormData.getAll` reads them on the web). The entries take the place of the first old entry of `name`. An empty list
/// removes them.
pub fn set_field_list(name: &str, values: &[String]) {
    FIELDS.with(|fields| {
        let mut fields = fields.borrow_mut();
        let at = fields.iter().position(|(field, _)| field == name);
        fields.retain(|(field, _)| field != name);
        if let Some(at) = at {
            let at = at.min(fields.len());
            fields.splice(
                at..at,
                values.iter().map(|value| (name.to_string(), value.clone())),
            );
        } else {
            fields.extend(values.iter().map(|value| (name.to_string(), value.clone())));
        }
    });
}

/// Removes the control `name` from the registry.
pub fn clear_field(name: &str) {
    FIELDS.with(|fields| fields.borrow_mut().retain(|(field, _)| field != name));
}

/// The name and value of every registered control, in registration order.
pub fn values() -> Vec<(String, String)> {
    FIELDS.with(|fields| fields.borrow().clone())
}
