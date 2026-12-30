//! The window of the passive tree (ui/tree.slint), for one hero build at a time. A click takes a node, with the ones on the way to
//! it, or gives it back. The tree is the content's, and the points are the build's (`companion_core::hero_builds`).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use companion_core::Language;
use companion_core::hero_builds::{Crusade, HeroBuild, Rank, Tree};
use companion_tree_slint::{PassiveTree, TreeLabel, TreeNodeView, TreeTotal, TreeWindow};
use rimelight_ui_kit::theme::Mode;
use slint::winit_030::WinitWindowAccessor as _;
use slint::{Color, ComponentHandle as _, Model as _, VecModel, Weak};

use crate::generated::AppWindow;
use crate::hero_builds::{build_at, change, suffix};
use crate::pages::{self, model};
use crate::theme;

/// How far from the middle the names of the sectors are, in the tree's units.
const LABELS: f64 = 920.0;

#[derive(Default)]
struct State {
    app: Weak<AppWindow>,
    window: Option<TreeWindow>,
    /// The page of the build the window shows.
    route: String,
    nodes: Rc<VecModel<TreeNodeView>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn window() -> Option<TreeWindow> {
    STATE.with(|state| {
        let state = state.borrow();
        state.window.as_ref().map(|window| window.clone_strong())
    })
}

fn route() -> String {
    STATE.with(|state| state.borrow().route.clone())
}

/// Opens the tree of the build at `route`, or brings the window to the front with it.
pub fn open(ui: &AppWindow, route: &str) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.app = ui.as_weak();
        route.clone_into(&mut state.route);
    });
    let window = match window().map_or_else(make, Ok) {
        Ok(window) => window,
        Err(reason) => {
            rimelight_platform::log_line(&format!("the passive tree: {reason}"));
            return;
        }
    };
    let portuguese = pages::language() == Language::Portuguese;
    theme::tree::install_ui_strings(&window, portuguese);
    fill(&window);
    if let Err(reason) = window.show() {
        rimelight_platform::log_line(&format!("the passive tree: {reason}"));
        return;
    }
    window.window().set_minimized(false);
    let _ = window
        .window()
        .with_winit_window(|system| system.focus_window());
}

/// The content, the language or the builds changed.
pub fn show_again() {
    if let Some(window) = window().filter(|w| w.window().is_visible()) {
        fill(&window);
    }
}

fn make() -> Result<TreeWindow, slint::PlatformError> {
    let window = TreeWindow::new()?;
    theme::tree::install_ui(&window, |_| {});
    // Its own colours are dark, so its buttons are too.
    theme::tree::set_mode(&window, Mode::Dark);
    let global = window.global::<PassiveTree>();
    global.on_click(|id| {
        spend(|crusade, build| {
            build.toggle_passive(crusade, &id);
        });
        preview(&id);
    });
    global.on_hover(|id| preview(&id));
    global.on_reset(|| spend(|_, build| build.passives.clear()));
    STATE.with(|state| state.borrow_mut().window = Some(window.clone_strong()));
    Ok(window)
}

fn spend(f: impl FnOnce(&Crusade, &mut HeroBuild)) {
    let (Some(content), Some(ui), Some(window)) = (
        pages::content(),
        STATE.with(|state| state.borrow().app.upgrade()),
        window(),
    ) else {
        return;
    };
    let crusade = content.library.crusade();
    change(&ui, &route(), |build| f(crusade, build));
    fill(&window);
}

/// Shows the way to the node under the pointer, and nothing for an empty id.
fn preview(id: &str) {
    let (Some(content), Some(window), Some(build)) =
        (pages::content(), window(), build_at(&route()))
    else {
        return;
    };
    let tree = &content.library.crusade().tree;
    let taken = tree.connected(&build.passives);
    let way: BTreeSet<String> = tree.path(&taken, id).into_iter().flatten().collect();
    let nodes = STATE.with(|state| state.borrow().nodes.clone());
    for row in 0..nodes.row_count() {
        if let Some(mut node) = nodes.row_data(row) {
            let on_path = way.contains(node.id.as_str());
            if node.on_path != on_path {
                node.on_path = on_path;
                nodes.set_row_data(row, node);
            }
        }
    }
    let lit: Vec<bool> = lit(tree, &taken);
    let commands = lines(tree, |a, b| {
        let new = |i: usize| way.contains(&tree.nodes[i].id);
        (new(a) || new(b)) && (new(a) || lit[a]) && (new(b) || lit[b])
    });
    window
        .global::<PassiveTree>()
        .set_path_lines(commands.into());
}

/// Which nodes are the player's: the taken ones and the starts.
fn lit(tree: &Tree, taken: &BTreeSet<String>) -> Vec<bool> {
    let nodes = tree.nodes.iter();
    nodes
        .map(|n| n.rank == Rank::Start || taken.contains(&n.id))
        .collect()
}

/// The lines that `wanted` picks, as path commands.
fn lines(tree: &Tree, wanted: impl Fn(usize, usize) -> bool) -> String {
    let links = tree.links.iter().filter(|(a, b)| wanted(*a, *b));
    let commands = links.map(|&(a, b)| {
        let (a, b) = (&tree.nodes[a], &tree.nodes[b]);
        format!("M {} {} L {} {} ", a.x, a.y, b.x, b.y)
    });
    commands.collect()
}

/// A `#rrggbb` colour, or the gold of the tree.
fn colour(text: &str) -> Color {
    let value = text
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6)
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .unwrap_or(0x00c9_a86a);
    let [_, r, g, b] = value.to_be_bytes();
    Color::from_rgb_u8(r, g, b)
}

/// The icon of a node, by the key of its first stat.
fn icon(key: &str) -> &'static str {
    const ICONS: [(&str, &str); 22] = [
        ("strength", "dumbbell"),
        ("dexterity", "move-up-right"),
        ("intelligence", "graduation-cap"),
        ("life", "heart"),
        ("mana", "diamond"),
        ("ward", "shield-check"),
        ("armour_penetration", "scissors"),
        ("penetration", "scissors"),
        ("armour", "shield"),
        ("resistance", "shield"),
        ("barrier", "shield-alert"),
        ("evasion", "eye-off"),
        ("deflection", "repeat"),
        ("movement", "fast-forward"),
        ("accuracy", "target"),
        ("finesse", "sparkles"),
        ("sleight", "hand"),
        ("alacrity", "timer"),
        ("critical", "star"),
        ("projectile", "send"),
        ("ailment", "bug"),
        ("healing", "heart-handshake"),
    ];
    let found = ICONS.iter().find(|(part, _)| key.contains(part));
    found.map_or("zap", |(_, icon)| icon)
}

/// Puts the build's tree in the window. The nodes are changed in place, so the one under the pointer stays.
fn fill(window: &TreeWindow) {
    let (Some(content), Some(build)) = (pages::content(), build_at(&route())) else {
        let _ = window.hide();
        return;
    };
    let language = pages::language();
    let tree = &content.library.crusade().tree;
    let taken = tree.connected(&build.passives);
    let amount = |value: f64| (value * 100.0).round() / 100.0;

    let views: Vec<TreeNodeView> = tree
        .nodes
        .iter()
        .map(|node| {
            let sector = tree.sectors.get(&node.sector);
            let detail = node.bonuses.iter().filter_map(|bonus| {
                let stat = tree.stats.get(&bonus.stat)?;
                Some(format!(
                    "+{}{} {}",
                    amount(bonus.amount),
                    suffix(&stat.unit),
                    stat.name.get(language)
                ))
            });
            let first = node.bonuses.first().and_then(|b| tree.stats.get(&b.stat));
            TreeNodeView {
                id: node.id.as_str().into(),
                x: node.x as f32,
                y: node.y as f32,
                radius: match node.rank {
                    Rank::Start => 46.0,
                    Rank::Small => 25.0,
                    Rank::Notable => 35.0,
                },
                start: node.rank == Rank::Start,
                big: node.rank != Rank::Small,
                icon: match node.rank {
                    Rank::Start => "compass",
                    _ => first.map_or("circle", |stat| icon(&stat.key)),
                }
                .into(),
                colour: colour(sector.map_or("", |s| &s.colour)),
                taken: taken.contains(&node.id),
                on_path: false,
                name: node.name.get(language).into(),
                detail: detail.collect::<Vec<_>>().join("\n").into(),
            }
        })
        .collect();

    // Each name sits out from the middle, the way its nodes are.
    let labels: Vec<TreeLabel> = tree
        .sectors
        .iter()
        .map(|(id, sector)| {
            let nodes = tree.nodes.iter().filter(|n| &n.sector == id);
            let (x, y) = nodes.fold((0.0, 0.0), |(x, y), n| (x + n.x, y + n.y));
            let length = f64::hypot(x, y).max(1.0);
            TreeLabel {
                x: (x / length * LABELS) as f32,
                y: (y / length * LABELS) as f32,
                text: sector.name.get(language).to_uppercase().into(),
                colour: colour(&sector.colour),
            }
        })
        .collect();

    let totals = tree
        .totals(&taken)
        .into_iter()
        .map(|(stat, sum)| TreeTotal {
            name: stat.name.get(language).into(),
            value: format!("+{}{}", amount(sum), suffix(&stat.unit)).into(),
        });

    let global = window.global::<PassiveTree>();
    let nodes = STATE.with(|state| state.borrow().nodes.clone());
    if nodes.row_count() == views.len() {
        for (row, view) in views.into_iter().enumerate() {
            nodes.set_row_data(row, view);
        }
    } else {
        nodes.set_vec(views);
    }
    global.set_nodes(nodes.into());
    global.set_labels(model(labels));
    global.set_totals(model(totals.collect()));
    let lit = lit(tree, &taken);
    global.set_lines(lines(tree, |_, _| true).into());
    global.set_taken_lines(lines(tree, |a, b| lit[a] && lit[b]).into());
    global.set_path_lines(Default::default());
    global.set_points(
        format!(
            "{} / {}",
            taken.len(),
            build.points(content.library.crusade())
        )
        .into(),
    );
    global.set_name(build.name.as_str().into());
}
