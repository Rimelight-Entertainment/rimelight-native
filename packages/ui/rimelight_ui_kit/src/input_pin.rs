//! Plain rules of the InputPin component (spec `InputPin`): which characters a cell accepts, and the value after a cell is
//! written. The value holds one character per cell in order; an empty cell is a space in the value, and trailing spaces
//! are dropped. `kind` is the `InputPinType` order: 0 numeric, 1 text, 2 alphanumeric.

/// True when `ch` may be typed into a cell of `kind`. Numeric takes ASCII digits, alphanumeric ASCII letters and digits;
/// text takes any character that is not a blank or a control character.
pub fn accepts_char(kind: i32, ch: char) -> bool {
    match kind {
        0 => ch.is_ascii_digit(),
        2 => ch.is_ascii_alphanumeric(),
        _ => !ch.is_whitespace() && !ch.is_control(),
    }
}

/// True when `text` is exactly one character that `kind` accepts.
pub fn accepts(text: &str, kind: i32) -> bool {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => accepts_char(kind, c),
        _ => false,
    }
}

/// The character in cell `index`, or an empty string when the cell is empty or out of range.
pub fn char_at(value: &str, index: i32) -> String {
    if index < 0 {
        return String::new();
    }
    match value.chars().nth(index as usize) {
        Some(c) if c != ' ' => c.to_string(),
        _ => String::new(),
    }
}

/// The value with cell `index` set to the typed key. An empty `typed` clears the cell. A key the kind does not accept
/// leaves the value unchanged, and so does an index outside the cells.
pub fn put(value: &str, length: i32, index: i32, typed: &str, kind: i32) -> String {
    let len = length.max(0) as usize;
    if index < 0 || index as usize >= len {
        return value.to_string();
    }
    let cell = if typed.is_empty() {
        ' '
    } else {
        match typed.chars().next() {
            Some(c) if accepts(typed, kind) => c,
            _ => return value.to_string(),
        }
    };
    let mut cells: Vec<char> = value.chars().take(len).collect();
    cells.resize(len, ' ');
    cells[index as usize] = cell;
    cells.iter().collect::<String>().trim_end().to_string()
}

/// True when every one of the `length` cells holds a character.
pub fn is_full(value: &str, length: i32) -> bool {
    let len = length.max(0) as usize;
    if len == 0 {
        return false;
    }
    let mut cells: Vec<char> = value.chars().take(len).collect();
    cells.resize(len, ' ');
    cells.iter().all(|c| *c != ' ')
}
