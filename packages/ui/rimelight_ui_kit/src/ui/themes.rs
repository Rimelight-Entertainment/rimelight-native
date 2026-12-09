//! The four web themes, ported verbatim from `packages/ui/src/components/{button,card,modal,dropdown-menu}/*.theme.ts`.
//! Each array of class strings is joined with a space. Classes the `ui` resolver does not know are skipped, as they are
//! on the web when a utility is outside the shared subset (`[&:not(...)]` selectors, `divide-*`, gradients, `data-[...]`
//! modifiers the resolver does not map).

/// `(slot, classes)` pairs.
pub type Classes = &'static [(&'static str, &'static str)];
/// The values of one variant key, each with its `(slot, classes)` pairs.
pub type Values = &'static [(&'static str, Classes)];
/// The `when` test of a compound variant: each variant key with the values it accepts.
pub type When = &'static [(&'static str, &'static [&'static str])];

/// A compound variant: its classes apply when every `when` key holds one of its values.
pub struct Compound {
    pub when: When,
    pub class: Classes,
}

/// A component theme: the base classes per slot, the variant tables, the compound variants and the default variant values.
pub struct Theme {
    pub name: &'static str,
    pub slots: &'static [&'static str],
    pub base: Classes,
    pub variants: &'static [(&'static str, Values)],
    pub compound: &'static [Compound],
    pub defaults: &'static [(&'static str, &'static str)],
}

/// Every theme the resolver knows. A component without an entry gets only its `extra` classes.
pub const THEMES: &[Theme] = &[BUTTON, CARD, MODAL, DROPDOWN_MENU];

pub const BUTTON: Theme = Theme {
    name: "button",
    slots: &[
        "root",
        "label",
        "leadingIcon",
        "leadingAvatar",
        "trailingIcon",
        "externalHint",
    ],
    base: &[
        (
            "root",
            "font-medium inline-flex items-center disabled:cursor-not-allowed aria-disabled:cursor-not-allowed disabled:opacity-75 aria-disabled:opacity-75 transition-colors outline-none select-none no-underline leading-none aria-invalid:border-error aria-invalid:ring-error/20",
        ),
        ("label", "truncate leading-none"),
        (
            "leadingIcon",
            "shrink-0 inline-flex items-center justify-center leading-none",
        ),
        ("leadingAvatar", "shrink-0"),
        (
            "trailingIcon",
            "shrink-0 inline-flex items-center justify-center leading-none",
        ),
        ("externalHint", "sr-only"),
    ],
    variants: &[
        (
            "fieldGroup",
            &[
                (
                    "horizontal",
                    &[(
                        "root",
                        "first:rounded-e-none last:rounded-s-none [&:not(:first-child):not(:last-child)]:rounded-none [&:not(:first-child)]:-ms-px focus-visible:z-[1]",
                    )],
                ),
                (
                    "vertical",
                    &[(
                        "root",
                        "first:rounded-b-none last:rounded-t-none [&:not(:first-child):not(:last-child)]:rounded-none [&:not(:first-child)]:-mt-px focus-visible:z-[1]",
                    )],
                ),
            ],
        ),
        (
            "variant",
            &[
                (
                    "solid",
                    &[(
                        "root",
                        "bg-[var(--rl-bg)] text-inverted hover:bg-[var(--rl-bg-hover)] active:bg-[var(--rl-bg-hover)] disabled:bg-[var(--rl-bg)] aria-disabled:bg-[var(--rl-bg)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--rl-ring)]",
                    )],
                ),
                (
                    "outline",
                    &[(
                        "root",
                        "ring ring-inset ring-[var(--rl-border)]/50 text-[var(--rl-text)] hover:bg-[var(--rl-bg)]/10 active:bg-[var(--rl-bg)]/10 disabled:bg-transparent aria-disabled:bg-transparent focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--rl-ring)]",
                    )],
                ),
                (
                    "soft",
                    &[(
                        "root",
                        "text-[var(--rl-text)] bg-[var(--rl-bg)]/10 hover:bg-[var(--rl-bg)]/15 active:bg-[var(--rl-bg)]/15 focus:outline-none focus-visible:bg-[var(--rl-bg)]/15 disabled:bg-[var(--rl-bg)]/10 aria-disabled:bg-[var(--rl-bg)]/10",
                    )],
                ),
                (
                    "subtle",
                    &[(
                        "root",
                        "text-[var(--rl-text)] ring ring-inset ring-[var(--rl-border)]/25 bg-[var(--rl-bg)]/10 hover:bg-[var(--rl-bg)]/15 active:bg-[var(--rl-bg)]/15 disabled:bg-[var(--rl-bg)]/10 aria-disabled:bg-[var(--rl-bg)]/10 focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--rl-ring)]",
                    )],
                ),
                (
                    "ghost",
                    &[(
                        "root",
                        "text-[var(--rl-text)] hover:bg-[var(--rl-bg)]/10 active:bg-[var(--rl-bg)]/10 focus:outline-none focus-visible:bg-[var(--rl-bg)]/10 disabled:bg-transparent aria-disabled:bg-transparent",
                    )],
                ),
                (
                    "link",
                    &[(
                        "root",
                        "text-[var(--rl-text)] hover:text-[var(--rl-text)]/75 active:text-[var(--rl-text)]/75 disabled:text-[var(--rl-text)] aria-disabled:text-[var(--rl-text)] focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-[var(--rl-ring)]",
                    )],
                ),
                (
                    "unstyled",
                    &[(
                        "root",
                        "cursor-pointer focus:outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--rl-ring)]",
                    )],
                ),
            ],
        ),
        (
            "size",
            &[
                ("xs", &[("root", "text-xs gap-1 leading-none")]),
                ("sm", &[("root", "text-xs gap-1.5 leading-none")]),
                ("md", &[("root", "text-sm gap-1.5 leading-none")]),
                ("lg", &[("root", "text-sm gap-2 leading-none")]),
                ("xl", &[("root", "text-base gap-2 leading-none")]),
            ],
        ),
        (
            "justify",
            &[
                ("start", &[("root", "justify-start")]),
                ("center", &[("root", "justify-center")]),
                ("end", &[("root", "justify-end")]),
                ("between", &[("root", "justify-between")]),
                ("around", &[("root", "justify-around")]),
                ("evenly", &[("root", "justify-evenly")]),
            ],
        ),
        (
            "block",
            &[(
                "true",
                &[
                    ("root", "w-full justify-center"),
                    ("trailingIcon", "ms-auto"),
                ],
            )],
        ),
        (
            "shape",
            &[
                (
                    "square",
                    &[("root", "aspect-square justify-center rounded-md")],
                ),
                ("rounded", &[("root", "rounded-md")]),
                ("pill", &[("root", "rounded-full")]),
                ("bare", &[("root", "p-0")]),
            ],
        ),
    ],
    compound: &[
        Compound {
            when: &[("color", &["neutral"]), ("variant", &["solid"])],
            class: &[(
                "root",
                "text-inverted bg-inverted hover:bg-inverted/90 active:bg-inverted/90 disabled:bg-inverted aria-disabled:bg-inverted focus:outline-none focus-visible:ring-2 focus-visible:ring-offset-2 focus-visible:ring-inverted",
            )],
        },
        Compound {
            when: &[("color", &["neutral"]), ("variant", &["outline"])],
            class: &[(
                "root",
                "ring ring-inset ring-accented text-default bg-default hover:bg-elevated active:bg-elevated disabled:bg-default aria-disabled:bg-default focus:outline-none focus-visible:ring-2 focus-visible:ring-inverted",
            )],
        },
        Compound {
            when: &[("color", &["neutral"]), ("variant", &["soft"])],
            class: &[(
                "root",
                "text-default bg-elevated hover:bg-accented/75 active:bg-accented/75 focus:outline-none focus-visible:bg-accented/75 disabled:bg-elevated aria-disabled:bg-elevated",
            )],
        },
        Compound {
            when: &[("color", &["neutral"]), ("variant", &["subtle"])],
            class: &[(
                "root",
                "ring ring-inset ring-accented text-default bg-elevated hover:bg-accented/75 active:bg-accented/75 disabled:bg-elevated aria-disabled:bg-elevated focus:outline-none focus-visible:ring-2 focus-visible:ring-inverted",
            )],
        },
        Compound {
            when: &[("color", &["neutral"]), ("variant", &["ghost"])],
            class: &[(
                "root",
                "text-default hover:bg-elevated active:bg-elevated focus:outline-none focus-visible:bg-elevated hover:disabled:bg-transparent hover:aria-disabled:bg-transparent",
            )],
        },
        Compound {
            when: &[("color", &["neutral"]), ("variant", &["link"])],
            class: &[(
                "root",
                "text-muted hover:text-default active:text-default disabled:text-muted aria-disabled:text-muted focus:outline-none focus-visible:ring-inset focus-visible:ring-2 focus-visible:ring-inverted",
            )],
        },
        Compound {
            when: &[("shape", &["rounded", "pill"]), ("size", &["xs"])],
            class: &[("root", "h-[var(--rl-size-control-xs)] px-2")],
        },
        Compound {
            when: &[("shape", &["square"]), ("size", &["xs"])],
            class: &[("root", "aspect-square h-[var(--rl-size-control-xs)] p-0")],
        },
        Compound {
            when: &[("shape", &["rounded", "pill"]), ("size", &["sm"])],
            class: &[("root", "h-[var(--rl-size-control-sm)] px-2.5")],
        },
        Compound {
            when: &[("shape", &["square"]), ("size", &["sm"])],
            class: &[("root", "aspect-square h-[var(--rl-size-control-sm)] p-0")],
        },
        Compound {
            when: &[("shape", &["rounded", "pill"]), ("size", &["md"])],
            class: &[("root", "h-[var(--rl-size-control-md)] px-2.5")],
        },
        Compound {
            when: &[("shape", &["square"]), ("size", &["md"])],
            class: &[("root", "aspect-square h-[var(--rl-size-control-md)] p-0")],
        },
        Compound {
            when: &[("shape", &["rounded", "pill"]), ("size", &["lg"])],
            class: &[("root", "h-[var(--rl-size-control-lg)] px-3")],
        },
        Compound {
            when: &[("shape", &["square"]), ("size", &["lg"])],
            class: &[("root", "aspect-square h-[var(--rl-size-control-lg)] p-0")],
        },
        Compound {
            when: &[("shape", &["rounded", "pill"]), ("size", &["xl"])],
            class: &[("root", "h-[var(--rl-size-control-xl)] px-3")],
        },
        Compound {
            when: &[("shape", &["square"]), ("size", &["xl"])],
            class: &[("root", "aspect-square h-[var(--rl-size-control-xl)] p-0")],
        },
        Compound {
            when: &[("loading", &["true"]), ("leading", &["true"])],
            class: &[("leadingIcon", "animate-spin")],
        },
        Compound {
            when: &[
                ("loading", &["true"]),
                ("leading", &["false"]),
                ("trailing", &["true"]),
            ],
            class: &[("trailingIcon", "animate-spin")],
        },
        Compound {
            when: &[("loading", &["true"]), ("trailing", &["true"])],
            class: &[("trailingIcon", "animate-spin")],
        },
    ],
    defaults: &[
        ("variant", "solid"),
        ("color", "primary"),
        ("size", "md"),
        ("justify", "center"),
        ("shape", "rounded"),
    ],
};

pub const CARD: Theme = Theme {
    name: "card",
    slots: &[
        "root",
        "header",
        "title",
        "description",
        "body",
        "footer",
        "overlay",
        "media",
        "image",
    ],
    base: &[
        ("root", "relative block rounded-lg overflow-hidden"),
        ("header", "p-4 sm:px-6"),
        ("title", "text-highlighted font-semibold"),
        ("description", "mt-1 text-muted text-sm"),
        ("body", "p-4 sm:p-6"),
        ("footer", "p-4 sm:px-6"),
        (
            "overlay",
            "absolute inset-0 z-10 flex flex-col justify-end p-4 sm:p-6 bg-gradient-to-t from-scrim/80 to-transparent text-on-scrim",
        ),
        ("media", "relative overflow-hidden"),
        ("image", "h-full w-full object-cover"),
    ],
    variants: &[(
        "variant",
        &[
            (
                "solid",
                &[
                    ("root", "bg-inverted text-inverted"),
                    ("title", "text-inverted"),
                    ("description", "text-dimmed"),
                ],
            ),
            (
                "outline",
                &[(
                    "root",
                    "bg-default ring ring-default divide-y divide-default",
                )],
            ),
            (
                "soft",
                &[("root", "bg-elevated/50 divide-y divide-default")],
            ),
            (
                "subtle",
                &[(
                    "root",
                    "bg-elevated/50 ring ring-default divide-y divide-default",
                )],
            ),
        ],
    )],
    compound: &[],
    defaults: &[("variant", "outline")],
};

pub const MODAL: Theme = Theme {
    name: "modal",
    slots: &[
        "root",
        "triggerWrapper",
        "trigger",
        "overlay",
        "content",
        "header",
        "heading",
        "body",
        "footer",
        "title",
        "description",
        "close",
        "actions",
    ],
    base: &[
        ("root", "relative inline-block"),
        ("triggerWrapper", "inline-flex cursor-pointer"),
        ("overlay", "fixed inset-0 z-50 data-[state=closed]:hidden!"),
        (
            "content",
            "bg-default flex flex-col focus:outline-none z-50 pointer-events-auto",
        ),
        (
            "header",
            "flex items-center gap-1.5 p-4 sm:px-6 min-h-14 relative border-b border-default/30",
        ),
        ("heading", "flex flex-col gap-1 min-w-0 flex-1"),
        ("body", "flex-1 p-4 sm:p-6"),
        (
            "footer",
            "flex items-center gap-1.5 p-4 sm:px-6 border-t border-default/30",
        ),
        ("title", "text-highlighted font-semibold text-base"),
        ("description", "mt-1 text-muted text-sm leading-relaxed"),
        ("close", "absolute top-4 right-4 end-4"),
        ("actions", "flex items-center gap-1.5 ml-auto"),
    ],
    variants: &[
        (
            "transition",
            &[(
                "true",
                &[
                    (
                        "overlay",
                        "transition-opacity duration-200 data-[state=open]:opacity-100 data-[state=closed]:opacity-0",
                    ),
                    (
                        "content",
                        "transition-all duration-200 data-[state=open]:scale-100 data-[state=open]:opacity-100 data-[state=closed]:scale-95 data-[state=closed]:opacity-0",
                    ),
                ],
            )],
        ),
        (
            "fullscreen",
            &[
                (
                    "true",
                    &[(
                        "content",
                        "fixed inset-0 rounded-none w-screen h-screen max-w-none max-h-none border-none",
                    )],
                ),
                (
                    "false",
                    &[(
                        "content",
                        "w-[calc(100vw-2rem)] max-w-lg rounded-lg shadow-lg ring ring-default",
                    )],
                ),
            ],
        ),
        (
            "backdrop",
            &[("true", &[("overlay", "bg-scrim/60 backdrop-blur-sm")])],
        ),
        ("modal", &[("false", &[("overlay", "pointer-events-none")])]),
        (
            "scrollable",
            &[
                (
                    "true",
                    &[
                        (
                            "overlay",
                            "overflow-y-auto grid place-items-center p-4 sm:py-8",
                        ),
                        ("content", "relative"),
                    ],
                ),
                (
                    "false",
                    &[
                        ("overlay", "flex items-center justify-center p-4 sm:p-6"),
                        (
                            "content",
                            "max-h-[calc(100dvh-2rem)] sm:max-h-[calc(100dvh-4rem)] overflow-hidden",
                        ),
                        ("body", "overflow-y-auto"),
                    ],
                ),
            ],
        ),
        (
            "size",
            &[
                ("xs", &[("content", "max-w-xs")]),
                ("sm", &[("content", "max-w-sm")]),
                ("md", &[("content", "max-w-lg")]),
                ("lg", &[("content", "max-w-2xl")]),
                ("xl", &[("content", "max-w-4xl")]),
            ],
        ),
    ],
    compound: &[],
    defaults: &[
        ("transition", "true"),
        ("fullscreen", "false"),
        ("backdrop", "true"),
        ("scrollable", "false"),
        ("modal", "true"),
        ("size", "md"),
    ],
};

pub const DROPDOWN_MENU: Theme = Theme {
    name: "dropdown-menu",
    slots: &[
        "root",
        "trigger",
        "triggerIcon",
        "body",
        "viewport",
        "group",
        "item",
        "itemLeadingIcon",
        "itemLeadingAvatar",
        "itemLabel",
        "itemTrailing",
        "itemTrailingKbds",
        "itemIndicator",
        "itemIndicatorIcon",
        "shortcut",
        "separator",
        "label",
        "arrow",
    ],
    base: &[
        ("root", "relative inline-block text-left"),
        (
            "trigger",
            "inline-flex justify-center items-center w-full rounded-md border border-default bg-default font-medium shadow-sm hover:bg-muted focus:outline-none focus:ring-2 focus:ring-primary focus:ring-offset-2 disabled:opacity-50 disabled:cursor-not-allowed data-[icon-only]:aspect-square data-[icon-only]:shrink-0 data-[icon-only]:px-1.5 data-[icon-only]:py-1.5",
        ),
        ("triggerIcon", "shrink-0"),
        (
            "body",
            "fixed z-[99999] mt-1 top-[var(--rl-dd-top,0px)] left-[var(--rl-dd-left,auto)] right-[var(--rl-dd-right,auto)] min-w-32 rounded-md border border-default bg-elevated p-1 text-highlighted shadow-md ring-1 ring-scrim/5 focus:outline-none flex flex-col gap-0.5",
        ),
        ("viewport", "flex flex-col gap-0.5"),
        ("group", "p-0.5 isolate flex flex-col gap-0.5"),
        (
            "item",
            "group relative flex w-full items-center gap-2 rounded-md hover:bg-accented hover:text-highlighted cursor-pointer disabled:pointer-events-none disabled:opacity-50 select-none transition-colors data-[color]:text-[var(--rl-text)] data-[color]:hover:bg-[var(--rl-bg)]/10",
        ),
        (
            "itemLeadingIcon",
            "shrink-0 size-4 text-muted group-hover:text-highlighted",
        ),
        (
            "itemLeadingAvatar",
            "shrink-0 size-4 rounded-full object-cover",
        ),
        ("itemLabel", "truncate flex-1 text-left"),
        (
            "itemTrailing",
            "ms-auto inline-flex gap-1.5 items-center text-xs text-muted",
        ),
        (
            "itemTrailingKbds",
            "hidden lg:inline-flex items-center gap-0.5 text-[10px] font-mono opacity-70 bg-muted px-1 rounded border border-default",
        ),
        (
            "itemIndicator",
            "shrink-0 size-4 flex items-center justify-center border border-default rounded bg-default",
        ),
        ("itemIndicatorIcon", "text-primary"),
        ("shortcut", "ml-auto text-xs tracking-widest text-muted"),
        ("separator", "-mx-1 my-1 h-px border-t border-default"),
        (
            "label",
            "px-2 py-1.5 text-xs font-semibold tracking-wider text-muted uppercase",
        ),
        (
            "arrow",
            "absolute -top-1.5 left-4 size-3 rotate-45 border-l border-t border-default bg-elevated",
        ),
    ],
    variants: &[(
        "size",
        &[
            (
                "xs",
                &[
                    ("trigger", "text-xs leading-none px-2 py-1 gap-1"),
                    ("item", "px-1.5 py-1 text-xs gap-1"),
                ],
            ),
            (
                "sm",
                &[
                    ("trigger", "text-xs leading-none px-2.5 py-1.5 gap-1.5"),
                    ("item", "px-2 py-1 text-xs gap-1.5"),
                ],
            ),
            (
                "md",
                &[
                    ("trigger", "text-sm leading-none px-2.5 py-1.5 gap-1.5"),
                    ("item", "px-2 py-1.5 text-sm gap-2"),
                ],
            ),
            (
                "lg",
                &[
                    ("trigger", "text-sm leading-none px-3 py-2 gap-2"),
                    ("item", "px-2.5 py-2 text-sm gap-2"),
                ],
            ),
            (
                "xl",
                &[
                    ("trigger", "text-base leading-none px-3 py-2 gap-2"),
                    ("item", "px-3 py-2.5 text-base gap-2.5"),
                ],
            ),
        ],
    )],
    compound: &[],
    defaults: &[("size", "md")],
};
