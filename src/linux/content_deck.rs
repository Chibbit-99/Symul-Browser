//! Native layout for the one selected, directly mounted BrowserView.

use cef::*;

/// A horizontal managed deck; one visible child receives the entire area.
pub(super) fn build(id: i32) -> Option<Panel> {
    let deck = panel_create(None)?;
    deck.set_id(id);
    deck.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }))?;
    Some(deck)
}

pub(super) fn layout(deck: &Panel) -> Option<BoxLayout> {
    deck.get_layout()?.as_box_layout()
}

/// The layout must be obtained from this same deck before reserving a tab.
pub(super) fn mount(deck: &Panel, layout: &BoxLayout, browser: &BrowserView) {
    let mut view = View::from(browser);
    deck.add_child_view(Some(&mut view));
    // CEF accepts flex only once the view is a direct child of this deck.
    layout.set_flex_for_view(Some(&mut view), 1);
}
