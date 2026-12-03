//! People, Companies and Tasks in the graph (S13, #390; ONTOLOGY §6).
//!
//! The graph view (`graph_view.rs`) owns the positions, the drag and the
//! filters; this draws the new kinds of vertex and the links between them
//! and the nodes. What is drawn is decided in `common::graph`
//! (`drawn_vertices`, `shown_links`), never here.
//!
//! A vertex is told apart by its shape and its icon, never by colour
//! alone: a person is a small circle with `person`, a company a rounded
//! square with `work`, a task a small square with `task_alt` (or
//! `hourglass_empty` while it waits). Its name is text: someone typed it.

use std::collections::HashMap;

use leptos::prelude::*;
use leptos_router::NavigateOptions;
use uuid::Uuid;
use web_sys::{MouseEvent, TouchEvent};

use common::graph::{DrawnVertex, GraphLink, LinkKind, VertexKind};

/// Where the canvas puts a vertex with no position yet (never, after a
/// load: every vertex is laid out). Matches the nodes' fallback.
const FALLBACK: (f64, f64) = (1500.0, 1000.0);
/// The name's pill sits this far below the vertex's centre.
const LABEL_DY: f64 = 26.0;
/// A name longer than this is cut on the canvas; its `<title>` has it all.
const LABEL_CHARS: usize = 40;

/// The view's signals a vertex needs to be dragged like a node.
#[derive(Clone, Copy)]
pub(crate) struct DragCtx {
    pub positions: RwSignal<HashMap<Uuid, (f64, f64)>>,
    pub drag_node: RwSignal<Option<Uuid>>,
    pub drag_offset: RwSignal<(f64, f64)>,
    pub did_drag: RwSignal<bool>,
    pub pan_x: RwSignal<f64>,
    pub pan_y: RwSignal<f64>,
    pub zoom: RwSignal<f64>,
    pub re_layouting: RwSignal<bool>,
    pub edge_create_mode: RwSignal<bool>,
}

impl DragCtx {
    fn at(self, id: Uuid) -> (f64, f64) {
        self.positions
            .with(|m| m.get(&id).copied().unwrap_or(FALLBACK))
    }

    /// A drag starts where the pointer took hold of the vertex. Not in
    /// edge-create mode (a link to a person is no edge) or while arranging.
    fn grab(self, id: Uuid, client_x: f64, client_y: f64) -> bool {
        if self.edge_create_mode.get_untracked() || self.re_layouting.get_untracked() {
            return false;
        }
        self.did_drag.set(false);
        let (vx, vy) = self
            .positions
            .with_untracked(|m| m.get(&id).copied().unwrap_or(FALLBACK));
        let mx = (client_x - self.pan_x.get_untracked()) / self.zoom.get_untracked();
        let my = (client_y - self.pan_y.get_untracked()) / self.zoom.get_untracked();
        self.drag_offset.set((mx - vx, my - vy));
        self.drag_node.set(Some(id));
        true
    }
}

/// Fill and outline of a kind. Muted, and none of the warm colours the
/// app keeps for urgency.
pub(crate) const fn vertex_colors(kind: VertexKind) -> (&'static str, &'static str) {
    match kind {
        VertexKind::Person => ("#7a6f9b", "#544b6e"),
        VertexKind::Company => ("#4b7f86", "#335a5f"),
        VertexKind::Task => ("#8a8178", "#5f5851"),
    }
}

/// The Material Symbols ligature of a kind (in the font subset).
pub(crate) const fn vertex_icon(kind: VertexKind, waiting: bool) -> &'static str {
    match kind {
        VertexKind::Person => "person",
        VertexKind::Company => "work",
        VertexKind::Task if waiting => "hourglass_empty",
        VertexKind::Task => "task_alt",
    }
}

/// Colour, dash and width of a link's line.
pub(crate) const fn link_style(kind: LinkKind) -> (&'static str, &'static str, &'static str) {
    match kind {
        LinkKind::Member => ("#8b80ad", "2,3", "1.2"),
        LinkKind::WorksAt => ("#5f9aa1", "6,3", "1.2"),
        LinkKind::TaskOf => ("#a8a29e", "none", "1.0"),
    }
}

fn cut(name: &str) -> String {
    if name.chars().count() <= LABEL_CHARS {
        name.to_string()
    } else {
        let mut s: String = name.chars().take(LABEL_CHARS - 1).collect();
        s.push('\u{2026}');
        s
    }
}

/// The lines of the links on screen, drawn under the vertices. `names`
/// holds every title and name on screen, for the line's `<title>`.
pub(crate) fn link_views(
    links: Vec<GraphLink>,
    names: &HashMap<Uuid, String>,
    ctx: DragCtx,
) -> Vec<AnyView> {
    links
        .into_iter()
        .map(|link| {
            let (color, dash, width) = link_style(link.kind);
            let dash_part = if dash == "none" {
                String::new()
            } else {
                format!(" stroke-dasharray: {dash};")
            };
            let style = format!(
                "stroke: {color}; stroke-width: {width}; stroke-opacity: 0.8; fill: none;{dash_part}"
            );
            let from = link.from;
            let to = link.to;
            let name = |id: &Uuid| names.get(id).cloned().unwrap_or_default();
            let words = match link.label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
                Some(label) => format!(
                    "{} \u{2014} {} \u{2014} {} ({label})",
                    name(&from),
                    link.kind.words(),
                    name(&to)
                ),
                None => format!("{} \u{2014} {} \u{2014} {}", name(&from), link.kind.words(), name(&to)),
            };
            let kind = match link.kind {
                LinkKind::Member => "member",
                LinkKind::WorksAt => "works_at",
                LinkKind::TaskOf => "task_of",
            };
            view! {
                <g data-link-kind=kind>
                    <line
                        x1=move || format!("{:.1}", ctx.at(from).0)
                        y1=move || format!("{:.1}", ctx.at(from).1)
                        x2=move || format!("{:.1}", ctx.at(to).0)
                        y2=move || format!("{:.1}", ctx.at(to).1)
                        style="stroke: transparent; stroke-width: 10;"
                    />
                    <line
                        x1=move || format!("{:.1}", ctx.at(from).0)
                        y1=move || format!("{:.1}", ctx.at(from).1)
                        x2=move || format!("{:.1}", ctx.at(to).0)
                        y2=move || format!("{:.1}", ctx.at(to).1)
                        style=style
                    />
                    <title>{words}</title>
                </g>
            }
            .into_any()
        })
        .collect()
}

/// The people, companies and tasks on screen. Opening one (double-click,
/// Enter or Space, a tap) goes to its page; a drag moves it, and the view
/// keeps where it was left (`end_drag_and_save`).
pub(crate) fn vertex_views<N>(
    vertices: Vec<DrawnVertex>,
    ctx: DragCtx,
    focused: RwSignal<Option<Uuid>>,
    navigate: N,
) -> Vec<AnyView>
where
    N: Fn(&str, NavigateOptions) + Clone + 'static,
{
    vertices
        .into_iter()
        .map(|v| {
            let id = v.id;
            let (fill, stroke) = vertex_colors(v.kind);
            let icon = vertex_icon(v.kind, v.waiting);
            let label = cut(&v.name);
            let pill_w = (label.chars().count() as f64 * 5.0 + 10.0).max(28.0);
            let aria = if v.waiting {
                format!("{}: {} (waiting)", v.kind.noun(), v.name)
            } else {
                format!("{}: {}", v.kind.noun(), v.name)
            };
            let full_name = v.name.clone();
            let href = v.href.clone();
            let open = {
                let nav = navigate.clone();
                let href = href.clone();
                move || nav(&href, NavigateOptions::default())
            };
            let open_key = open.clone();
            let open_dbl = open.clone();
            let open_tap = open;
            let kind_attr = v.kind.as_str();
            let shape: AnyView = match v.kind {
                VertexKind::Person => view! {
                    <circle
                        cx=move || format!("{:.1}", ctx.at(id).0)
                        cy=move || format!("{:.1}", ctx.at(id).1)
                        r="15"
                        style=format!("fill: {fill}; stroke: {stroke}; stroke-width: 1.5px;")
                    />
                }
                .into_any(),
                VertexKind::Company => view! {
                    <rect
                        x=move || format!("{:.1}", ctx.at(id).0 - 15.0)
                        y=move || format!("{:.1}", ctx.at(id).1 - 15.0)
                        width="30"
                        height="30"
                        rx="7"
                        style=format!("fill: {fill}; stroke: {stroke}; stroke-width: 1.5px;")
                    />
                }
                .into_any(),
                VertexKind::Task => view! {
                    <rect
                        x=move || format!("{:.1}", ctx.at(id).0 - 11.0)
                        y=move || format!("{:.1}", ctx.at(id).1 - 11.0)
                        width="22"
                        height="22"
                        rx="4"
                        style=format!("fill: {fill}; stroke: {stroke}; stroke-width: 1.5px;")
                    />
                }
                .into_any(),
            };
            view! {
                <g
                    data-vertex-kind=kind_attr
                    data-vertex-id=id.to_string()
                    tabindex="0"
                    role="button"
                    aria-label=aria
                    style=move || {
                        if ctx.edge_create_mode.get() { "cursor: not-allowed;" } else { "cursor: grab;" }
                    }
                    on:focusin=move |_| focused.set(Some(id))
                    on:focusout=move |_| {
                        if focused.get_untracked() == Some(id) {
                            focused.set(None);
                        }
                    }
                    on:keydown=move |ev: web_sys::KeyboardEvent| {
                        let k = ev.key();
                        if k == "Enter" || k == " " {
                            ev.prevent_default();
                            open_key();
                        }
                    }
                    on:click=move |ev: MouseEvent| {
                        // The click that ends a drag opens nothing.
                        ev.stop_propagation();
                        if ctx.did_drag.get_untracked() {
                            ctx.did_drag.set(false);
                        }
                    }
                    on:dblclick=move |ev: MouseEvent| {
                        ev.stop_propagation();
                        if !ctx.edge_create_mode.get_untracked() {
                            open_dbl();
                        }
                    }
                    on:mousedown=move |ev: MouseEvent| {
                        if ctx.grab(id, f64::from(ev.client_x()), f64::from(ev.client_y())) {
                            ev.stop_propagation();
                            ev.prevent_default();
                        }
                    }
                    on:touchstart=move |ev: TouchEvent| {
                        ev.stop_propagation();
                        ev.prevent_default();
                        ctx.did_drag.set(false);
                        if let Some(t) = ev.touches().get(0) {
                            ctx.grab(id, f64::from(t.client_x()), f64::from(t.client_y()));
                        }
                    }
                    on:touchend=move |ev: TouchEvent| {
                        // The canvas's own touchend saves the drag; a tap
                        // (no movement) opens the vertex.
                        if ctx.did_drag.get_untracked() || ctx.re_layouting.get_untracked() {
                            return;
                        }
                        ev.stop_propagation();
                        ctx.drag_node.set(None);
                        if !ctx.edge_create_mode.get_untracked() {
                            open_tap();
                        }
                    }
                >
                    <title>{full_name}</title>
                    {move || (focused.get() == Some(id)).then(|| view! {
                        <circle
                            cx=move || format!("{:.1}", ctx.at(id).0)
                            cy=move || format!("{:.1}", ctx.at(id).1)
                            r="24"
                            style="fill: none; stroke: #0ea5e9; stroke-width: 2.5px; pointer-events: none;"
                        />
                    })}
                    {shape}
                    <text
                        x=move || format!("{:.1}", ctx.at(id).0)
                        y=move || format!("{:.1}", ctx.at(id).1)
                        style="text-anchor: middle; dominant-baseline: central; \
                               font-family: 'Material Symbols Outlined'; font-size: 13px; \
                               fill: rgba(255,255,255,0.92); pointer-events: none; user-select: none;"
                    >
                        {icon}
                    </text>
                    <rect
                        x=move || format!("{:.1}", ctx.at(id).0 - pill_w / 2.0)
                        y=move || format!("{:.1}", ctx.at(id).1 + LABEL_DY - 10.0)
                        width=format!("{pill_w:.1}")
                        height="13"
                        rx="3"
                        style="fill: rgba(0,0,0,0.55); pointer-events: none;"
                    />
                    <text
                        x=move || format!("{:.1}", ctx.at(id).0)
                        y=move || format!("{:.1}", ctx.at(id).1 + LABEL_DY)
                        style="text-anchor: middle; font-size: 8.5px; font-weight: 500; \
                               fill: #ffffff; pointer-events: none;"
                    >
                        {label}
                    </text>
                </g>
            }
            .into_any()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_cut_on_the_canvas_only() {
        assert_eq!(cut("Ada"), "Ada");
        let long = "x".repeat(60);
        let shown = cut(&long);
        assert_eq!(shown.chars().count(), LABEL_CHARS);
        assert!(shown.ends_with('\u{2026}'));
    }

    #[test]
    fn every_kind_has_its_own_shape_word_and_icon() {
        assert_eq!(vertex_icon(VertexKind::Task, true), "hourglass_empty");
        assert_ne!(
            vertex_icon(VertexKind::Person, false),
            vertex_icon(VertexKind::Company, false)
        );
        assert_ne!(
            link_style(LinkKind::Member).1,
            link_style(LinkKind::WorksAt).1
        );
    }
}
