use ratatui::buffer::CellWidth;
use ratatui::text::{Line, Span};

use super::fit_text;
use super::guard::{LABEL, TEXT_ROOM, labelled};
use super::problems::wrap;
use crate::app::hard_wrap;
use crate::owner::Before;
use crate::theme::Theme;
use crate::undo::{GoBack, Image};

const ROOM: usize = TEXT_ROOM - LABEL;
const CONTAINER_MAX: usize = 20;
const NONE: &str = "none";
const REST: &str = "Everything else in the pod template goes back as well.";
const OTHERS: &str = "Other settings of the template differ.";

// The end stays: that is where two versions of an image differ.
pub fn fit_start(text: &str, room: usize) -> String {
    let rows = hard_wrap(text, room, room);
    if rows.len() < 2 {
        return text.to_owned();
    }
    let span = Span::raw(text);
    let parts: Vec<&str> = span
        .styled_graphemes(span.style)
        .map(|g| g.symbol)
        .collect();
    let (mut from, mut used) = (text.len(), 1);
    for part in parts.iter().rev() {
        used += usize::from(part.cell_width());
        if used > room {
            break;
        }
        from -= part.len();
    }
    format!("…{}", &text[from..])
}

fn image_rows(image: &Image, named: bool) -> Vec<String> {
    let name = match named {
        true => format!("{}: ", fit_text(&image.container, CONTAINER_MAX)),
        false => String::new(),
    };
    let text = |image: &Option<String>| image.clone().unwrap_or_else(|| NONE.into());
    let (old, new) = (text(&image.old), text(&image.new));
    let room = ROOM - name.chars().count();
    if !image.changed {
        const BOTH: &str = " in both";
        return vec![format!(
            "{name}{}{BOTH}",
            fit_start(&old, room - BOTH.len())
        )];
    }
    let row = format!("{name}{old} → {new}");
    match hard_wrap(&row, ROOM, ROOM).len() {
        1 => vec![row],
        _ => vec![
            format!("{name}{} →", fit_start(&old, room - 2)),
            fit_start(&new, ROOM),
        ],
    }
}

const KEY_IMAGE: usize = 38;

pub fn key_row(before: &Before) -> String {
    let image = before.image.as_deref().filter(|image| !image.is_empty());
    let image = image.map(|image| format!(" ({})", fit_start(image, KEY_IMAGE)));
    let image = image.unwrap_or_default();
    format!("  u go back to revision {}{image}", before.revision)
}

// At most `most` containers, the changed ones first.
pub fn images(to: &GoBack, most: usize, t: &Theme) -> Vec<Line<'static>> {
    let all = &to.images;
    let named = all.len() > 1;
    let shown = all.iter().take(most);
    let mut rows: Vec<String> = shown.flat_map(|i| image_rows(i, named)).collect();
    match all.len().saturating_sub(most) {
        0 => {}
        1 => rows.push("and 1 more container".into()),
        more => rows.push(format!("and {more} more containers")),
    }
    let same = !all.iter().any(|i| i.changed);
    match (same, rows.as_mut_slice()) {
        (true, [only]) if !named => {
            rows = wrap(
                &format!("{only}; other settings of the template differ."),
                ROOM,
            );
        }
        (true, _) => rows.push(OTHERS.into()),
        (false, _) => rows.push(REST.into()),
    }
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    labelled("Image", &rows, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 50 hidden characters, written out, push the tag past the cut.
    #[test]
    fn an_image_that_changes_only_after_the_cut_is_not_told_as_the_same() {
        use k8s_openapi::serde_json::{from_value, json};
        let object = |tag: &str| {
            let image = format!("a{}:{tag}", "\u{200b}".repeat(50));
            let containers = json!([{"name": "web", "image": image}]);
            from_value(json!({"metadata": {"name": "web"},
                "spec": {"template": {"spec": {"containers": containers}}}}))
            .unwrap()
        };
        let target = crate::ops::Target {
            kind: crate::ops::Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u".into(),
        };
        let back = |now: &str| crate::undo::go_back(&target, &object(now), &object("1")).0;
        let text = |now: &str| {
            let lines = images(&back(now), 3, &Theme::default());
            let text: String = lines.iter().map(ToString::to_string).collect();
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        assert!(text("1").contains("in both"), "{}", text("1"));
        assert!(!text("2").contains("in both"), "{}", text("2"));
        assert_ne!(back("2"), back("3"), "the check before sending misses it");
    }

    #[test]
    fn the_key_of_a_popup_names_the_version_and_the_image_when_it_is_known() {
        let row = |image: Option<&str>| {
            key_row(&Before {
                revision: 1,
                image: image.map(Into::into),
            })
        };
        let known = "  u go back to revision 1 (busybox:1.36.1)";
        assert_eq!(row(Some("busybox:1.36.1")), known);
        assert_eq!(row(None), "  u go back to revision 1");
        let long = row(Some(&format!("{}:1.2", "r".repeat(300))));
        assert!(
            long.ends_with("rrr:1.2)") && long.chars().count() <= 70,
            "{long}"
        );
    }
}
