use symul_portable::tab_controls::{Control, Intent, TabControls, TabSnapshot};

#[test]
fn an_enabled_control_needs_the_same_tab_and_fresh_availability() {
    let rendered = TabSnapshot {
        id: 17,
        can_go_back: true,
        can_go_forward: false,
        is_loading: false,
    };
    let controls = TabControls::new(Some(rendered));
    let mut other = rendered;
    other.id = 18;
    let mut changed = rendered;
    changed.can_go_back = false;
    changed.can_go_forward = true;

    assert!(controls.is_enabled(Control::Back));
    assert!(!controls.is_enabled(Control::Forward));
    assert_eq!(controls.select(Control::Back, Some(other)), None);
    assert_eq!(controls.select(Control::Back, Some(changed)), None);
    assert_eq!(controls.select(Control::Forward, Some(changed)), None);
    assert_eq!(controls.select(Control::Back, None), None);
    assert_eq!(
        controls.select(Control::Back, Some(rendered)),
        Some(Intent::Back(17))
    );
}

#[test]
fn completing_navigation_invalidates_stop_until_controls_are_rendered_again() {
    let loading = TabSnapshot {
        id: 29,
        can_go_back: false,
        can_go_forward: true,
        is_loading: true,
    };
    let mut finished = loading;
    finished.is_loading = false;
    let loading_controls = TabControls::new(Some(loading));
    let finished_controls = TabControls::new(Some(finished));
    let no_tab = TabControls::new(None);

    assert_eq!(no_tab.select(Control::Reload, Some(finished)), None);
    assert_eq!(
        loading_controls.select(Control::Stop, Some(loading)),
        Some(Intent::Stop(29))
    );
    let stale_stop = loading_controls.select(Control::Stop, Some(finished));
    assert_eq!(stale_stop, None);
    assert_eq!(
        finished_controls.select(Control::Reload, Some(finished)),
        Some(Intent::Reload(29))
    );
    let stale_reload = finished_controls.select(Control::Reload, Some(loading));
    assert_eq!(stale_reload, None);
    assert_eq!(
        finished_controls.select(Control::Forward, Some(finished)),
        Some(Intent::Forward(29))
    );
}
