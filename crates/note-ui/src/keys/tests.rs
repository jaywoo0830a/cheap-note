use super::*;

#[test]
fn every_chord_parses() {
    for os in [OperatingSystem::Mac, OperatingSystem::Linux] {
        for spec in chord::ALL {
            Keystroke::parse_with_os(spec, os).unwrap();
        }
    }
}

#[test]
fn a_label_names_the_key_and_not_the_spec() {
    for (spec, os) in chord::ALL
        .into_iter()
        .flat_map(|spec| [OperatingSystem::Mac, OperatingSystem::Linux].map(|os| (spec, os)))
    {
        let written = label(spec, os);

        assert!(
            !written.contains("secondary"),
            "{written} still says `secondary`"
        );
        assert!(
            written.ends_with(&spec[spec.len() - 1..].to_uppercase()),
            "{written} does not end with the key it is bound to"
        );
    }
}

#[test]
fn binding_and_label_choose_the_same_primary_modifier() {
    for os in [
        OperatingSystem::Mac,
        OperatingSystem::Linux,
        OperatingSystem::Unknown,
    ] {
        let key = Keystroke::parse_with_os(chord::UNDO, os).unwrap();
        assert_eq!(
            label(chord::UNDO, os),
            if key.modifiers.platform {
                "⌘Z"
            } else {
                "Ctrl+Z"
            }
        );
        assert_eq!(label("z", os), "Z");
    }
}

#[test]
fn a_tooltip_is_a_sentence_with_a_key_in_it() {
    let tips = Shortcuts::new(OperatingSystem::Linux);
    for text in [
        tips.undo.as_str(),
        tips.redo.as_str(),
        tips.mark.as_str(),
        tips.contents.as_str(),
    ] {
        assert!(text.contains(" ("), "{text} names no chord");
        assert!(!text.contains("secondary"), "{text} names a binding");
    }
}

/// The words are the platform's: words joined with `+` where Ctrl is the command key.
#[test]
fn a_chord_with_control_uses_plus_separators() {
    let tips = Shortcuts::new(OperatingSystem::Linux);
    assert_eq!(tips.label(chord::UNDO), "Ctrl+Z");
    assert_eq!(tips.label(chord::PALETTE), "Ctrl+Shift+C");
    assert_eq!(tips.label(chord::TURN_PAGES_CCW), "Ctrl+Alt+Shift+R");
    // The same key the Mac writes, with the platform's own command key and its separator.
    assert_eq!(tips.label(chord::BAR), "Ctrl+\\");
    assert_eq!(tips.bar.as_str(), "Show or hide the bar (Ctrl+\\)");
    assert_eq!(tips.mark.as_str(), "Bookmark this page (Ctrl+B)");
    assert_eq!(tips.redo.as_str(), "Redo (Ctrl+Y)");
}

/// And the other way round: `⇧⌘C`, with no separator, `⌥` and `⇧` before `⌘`.
#[test]
fn a_chord_is_written_the_mac_way() {
    let tips = Shortcuts::new(OperatingSystem::Mac);
    assert_eq!(tips.label(chord::UNDO), "⌘Z");
    assert_eq!(tips.label(chord::PALETTE), "⇧⌘C");
    assert_eq!(tips.label(chord::TURN_PAGES_CCW), "⌥⇧⌘R");
    // The bar's toggle, on the one key both platforms spell the same way: no shift, and the backslash
    // itself — a spec left as `secondary-\` would come back unchanged and this would be the failing line.
    assert_eq!(tips.label(chord::BAR), "⌘\\");
    assert_eq!(tips.bar.as_str(), "Show or hide the bar (⌘\\)");
    assert_eq!(tips.mark.as_str(), "Bookmark this page (⌘B)");
    assert_eq!(tips.redo.as_str(), "Redo (⇧⌘Z)");
}
