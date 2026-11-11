//! Renders Mermaid diagrams to SVG with Pele (<https://pele.run>).
//!
//! Pele is a JavaScript library, so its bundle (`vendor/pele`, v1.13.0) runs
//! in an embedded QuickJS engine on a thread of its own. Nothing is loaded
//! until the first diagram is shown, and diagram text never reaches the
//! network: links and images are turned off.
//!
//! Pele's SVG is themed by CSS custom properties, which GPUI's SVG rasterizer
//! doesn't understand, so [`flatten`] writes the colors of a [`Palette`] into
//! the markup. Pele's output is kept unthemed, which makes switching themes
//! cheap.

use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rquickjs::{Context, Function, Object, Runtime};

use crate::zoom::Rect;

const PELE: &str = include_str!("../vendor/pele/pele.global.js");
/// Pele has no timeout of its own, and a note's text shouldn't be able to hang
/// the renderer.
const RENDER_TIMEOUT: Duration = Duration::from_secs(2);
const MEMORY_LIMIT: usize = 256 * 1024 * 1024;
const WORKER_STACK: usize = 8 * 1024 * 1024;
const JS_STACK: usize = 4 * 1024 * 1024;
/// Options stay here, out of reach of diagram text.
///
/// Below a width Pele lays diagrams out vertically by itself. Above it, one that
/// still doesn't fit gets the same treatment rather than shrinking to nothing.
const SETUP: &str = "globalThis.renderMermaid = (source, maxWidth) => {
    const options = { maxWidth, links: false, images: false };
    if (maxWidth == null) return pele.render(source, { ...options, responsive: false });
    const fitted = pele.render(source, options);
    if (fitted.width <= maxWidth) return fitted;
    const vertical = pele.render(source, { ...options, directionBreakpoint: maxWidth + 1 });
    return vertical.width < fitted.width ? vertical : fitted;
};";

/// A rendered diagram, before theming. Sizes are in points.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagram {
    pub svg: String,
    pub width: f32,
    pub height: f32,
}

type Reply = Sender<Result<Diagram, String>>;
type Job = (String, Option<f32>, Reply);

/// Renders `source`, blocking until the worker answers. With a `max_width` it
/// is laid out to fit where it can; without one it gets its natural layout.
/// Call it off the UI thread. An `Err` is a message to show the reader.
pub fn render(source: &str, max_width: Option<f32>) -> Result<Diagram, String> {
    static WORKER: OnceLock<Sender<Job>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (jobs, inbox) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("mermaid".into())
            .stack_size(WORKER_STACK)
            .spawn(move || {
                let engine = Engine::new();
                for (source, max_width, reply) in inbox {
                    let result = match &engine {
                        Ok(engine) => engine.render(&source, max_width),
                        Err(error) => Err(error.clone()),
                    };
                    reply.send(result).ok();
                }
            })
            .expect("spawn the Mermaid worker");
        jobs
    });
    let (reply, answer) = mpsc::channel();
    worker
        .send((source.to_string(), max_width, reply))
        .map_err(|_| "The diagram renderer stopped.".to_string())?;
    answer
        .recv()
        .map_err(|_| "The diagram renderer stopped.".to_string())?
}

struct Engine {
    // Declared before the runtime it belongs to, so it is dropped first.
    context: Context,
    _runtime: Runtime,
    deadline: Arc<Mutex<Instant>>,
}

impl Engine {
    fn new() -> Result<Self, String> {
        let describe = |e: rquickjs::Error| format!("Couldn't start the diagram renderer: {e}");
        let runtime = Runtime::new().map_err(describe)?;
        runtime.set_memory_limit(MEMORY_LIMIT);
        runtime.set_max_stack_size(JS_STACK);
        let context = Context::full(&runtime).map_err(describe)?;
        context
            .with(|cx| {
                cx.eval::<(), _>(PELE)?;
                cx.eval::<(), _>(SETUP)
            })
            .map_err(describe)?;
        // Armed only after loading, which is trusted and only happens once.
        let deadline = Arc::new(Mutex::new(Instant::now() + RENDER_TIMEOUT));
        let expires = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || {
            Instant::now() > *expires.lock().unwrap()
        })));
        Ok(Self {
            context,
            _runtime: runtime,
            deadline,
        })
    }

    fn render(&self, source: &str, max_width: Option<f32>) -> Result<Diagram, String> {
        *self.deadline.lock().unwrap() = Instant::now() + RENDER_TIMEOUT;
        self.context.with(|cx| {
            let result = (|| {
                let render: Function = cx.globals().get("renderMermaid")?;
                let out: Object = render.call((source, max_width))?;
                Ok::<_, rquickjs::Error>(Diagram {
                    svg: out.get("svg")?,
                    width: out.get("width")?,
                    height: out.get("height")?,
                })
            })();
            result.map_err(|error| match error {
                rquickjs::Error::Exception => cx
                    .catch()
                    .as_exception()
                    .and_then(|e| e.message())
                    // Later lines repeat the diagram's text, which is shown anyway.
                    .and_then(|m| m.lines().next().map(str::to_string))
                    .filter(|message| !message.is_empty() && message != "interrupted")
                    .unwrap_or_else(|| "This diagram took too long to draw.".to_string()),
                other => other.to_string(),
            })
        })
    }
}

// ---- theming ---------------------------------------------------------------

/// The colors a diagram is drawn in, as `0xRRGGBB`. Everything else is mixed
/// from these, so diagrams follow any page color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub background: u32,
    pub foreground: u32,
    pub accent: u32,
}

impl Palette {
    /// The value of one of Pele's theme variables. Those not listed (chart
    /// series colors, for instance) keep Pele's defaults.
    fn value(&self, variable: &str) -> Option<String> {
        let ink = |amount| hex(mix(self.foreground, self.background, amount));
        Some(match variable {
            "--pele-bg" => hex(self.background),
            "--pele-fg" => hex(self.foreground),
            "--pele-muted" => ink(0.6),
            "--pele-line" => ink(0.7),
            "--pele-surface" => ink(0.07),
            "--pele-surface-alt" => ink(0.13),
            "--pele-border" => ink(0.4),
            "--pele-accent" => hex(self.accent),
            _ => return None,
        })
    }
}

/// `svg`, already flattened, cut down to `region` (in the diagram's own
/// coordinates) and sized to draw at `scale`, on an opaque background so it can
/// cover a blurrier copy of itself.
pub fn crop(svg: &str, region: &Rect, scale: f32, background: u32) -> Option<String> {
    let len = tag_len(svg)?;
    let mut root = svg[..len - 1].to_string();
    for attribute in ["viewBox", "width", "height"] {
        root = without_attribute(&root, attribute);
    }
    let Rect {
        x,
        y,
        width,
        height,
    } = *region;
    Some(format!(
        "{root} viewBox=\"{x} {y} {width} {height}\" width=\"{}\" height=\"{}\">\
         <rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" fill=\"{}\"/>{}",
        width * scale,
        height * scale,
        hex(background),
        &svg[len..],
    ))
}

/// `a * amount + b * (1 - amount)`, per channel.
fn mix(a: u32, b: u32, amount: f32) -> u32 {
    [16, 8, 0].iter().fold(0, |out, shift| {
        let channel = |c: u32| ((c >> shift) & 0xff) as f32;
        let value = channel(a) * amount + channel(b) * (1. - amount);
        out | ((value.round() as u32) << shift)
    })
}

fn hex(color: u32) -> String {
    format!("#{color:06x}")
}

fn parse_hex(color: &str) -> Option<u32> {
    let digits = color.trim().strip_prefix('#')?;
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(value),
        3 => {
            Some(((value & 0xf00) * 0x1100) | ((value & 0x0f0) * 0x110) | ((value & 0x00f) * 0x11))
        }
        _ => None,
    }
}

/// Rewrites Pele's SVG into plain SVG in the colors of `palette`: `var()` and
/// `color-mix()` become literal values and CSS corner radii become attributes.
/// Only tags are touched, so a label that reads `var(--x)` stays as written.
pub fn flatten(svg: &str, palette: &Palette) -> String {
    let mut variables = HashMap::new();
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    let mut root = true;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let Some(len) = tag_len(&rest[start..]) else {
            rest = &rest[start..];
            break;
        };
        let tag = &rest[start..start + len];
        if root && tag.starts_with("<svg") {
            variables = root_variables(tag);
            root = false;
        }
        flatten_tag(tag, &variables, palette, &mut out);
        rest = &rest[start + len..];
    }
    out.push_str(rest);
    out
}

/// Length of the tag `text` starts with, minding `>` in attribute values.
fn tag_len(text: &str) -> Option<usize> {
    let mut quote = None;
    for (ix, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), _) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(ix + 1),
            _ => {}
        }
    }
    None
}

/// The value and byte range of a tag's `style` attribute.
fn style_attribute(tag: &str) -> Option<(&str, std::ops::Range<usize>)> {
    let start = tag.find(" style=\"")?;
    let value = start + " style=\"".len();
    let end = value + tag[value..].find('"')?;
    Some((&tag[value..end], start..end + 1))
}

/// The custom properties set on the root element (`--_fg:var(--pele-fg,…)`).
fn root_variables(tag: &str) -> HashMap<String, String> {
    let Some((style, _)) = style_attribute(tag) else {
        return HashMap::new();
    };
    declarations(style)
        .into_iter()
        .filter_map(|declaration| {
            let (name, value) = declaration.split_once(':')?;
            let name = name.trim();
            name.starts_with("--")
                .then(|| (name.to_string(), value.trim().to_string()))
        })
        .collect()
}

/// Splits CSS declarations at `;`, except inside parentheses and at the end of
/// XML entities such as `&quot;`.
fn declarations(style: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start, mut in_entity) = (0, 0, false);
    for (ix, c) in style.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            '&' => in_entity = true,
            ';' if in_entity => in_entity = false,
            ';' if depth == 0 => {
                parts.push(&style[start..ix]);
                start = ix + 1;
            }
            _ => {}
        }
    }
    parts.push(&style[start..]);
    parts
}

fn flatten_tag(
    tag: &str,
    variables: &HashMap<String, String>,
    palette: &Palette,
    out: &mut String,
) {
    let Some((style, range)) = style_attribute(tag) else {
        out.push_str(&resolve(tag, variables, palette));
        return;
    };
    let mut kept = Vec::new();
    let mut radius = None;
    for declaration in declarations(style) {
        let declaration = declaration.trim();
        if declaration.starts_with("--") {
            continue;
        }
        let value = resolve(declaration, variables, palette);
        match value.strip_prefix("rx:") {
            Some(rx) => radius = css_length(rx),
            None if !value.is_empty() => kept.push(value),
            None => {}
        }
    }
    let mut before = resolve(&tag[..range.start], variables, palette);
    let mut after = resolve(&tag[range.end..], variables, palette);
    if radius.is_some() {
        before = without_attribute(&before, "rx");
        after = without_attribute(&after, "rx");
    }
    out.push_str(&before);
    if !kept.is_empty() {
        out.push_str(&format!(" style=\"{}\"", kept.join(";")));
    }
    if let Some(radius) = radius {
        out.push_str(&format!(" rx=\"{radius}\""));
    }
    out.push_str(&after);
}

fn without_attribute(attributes: &str, name: &str) -> String {
    let needle = format!(" {name}=\"");
    let Some(start) = attributes.find(&needle) else {
        return attributes.to_string();
    };
    let value = start + needle.len();
    let Some(len) = attributes[value..].find('"') else {
        return attributes.to_string();
    };
    format!("{}{}", &attributes[..start], &attributes[value + len + 1..])
}

/// `4px` or `min(4px,6.5px)` as a number.
fn css_length(value: &str) -> Option<f32> {
    let value = value.trim();
    let number = |v: &str| v.trim().trim_end_matches("px").parse::<f32>().ok();
    match value.strip_prefix("min(").and_then(|v| v.strip_suffix(')')) {
        Some(list) => list.split(',').filter_map(number).reduce(f32::min),
        None => number(value),
    }
}

/// Replaces each `var()`, then each `color-mix()`, in `text`.
fn resolve(text: &str, variables: &HashMap<String, String>, palette: &Palette) -> String {
    let text = replace_calls(text, "var(", &|args| {
        let (name, fallback) = match split_top_level(args) {
            Some((name, fallback)) => (name.trim(), Some(fallback)),
            None => (args.trim(), None),
        };
        let value = palette
            .value(name)
            .or_else(|| variables.get(name).cloned())
            .or_else(|| fallback.map(str::to_string))
            .unwrap_or_default();
        resolve(&value, variables, palette)
    });
    replace_calls(&text, "color-mix(", &color_mix)
}

/// Replaces every `name…)` call in `text` with `f(arguments)`.
fn replace_calls(text: &str, name: &str, f: &dyn Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(name) {
        let args = start + name.len();
        let mut depth = 1;
        let Some(end) = rest[args..].char_indices().find_map(|(ix, c)| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(args + ix)
        }) else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str(&f(&rest[args..end]));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Splits at the first comma outside parentheses.
fn split_top_level(args: &str) -> Option<(&str, &str)> {
    let mut depth = 0;
    for (ix, c) in args.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => return Some((&args[..ix], &args[ix + 1..])),
            _ => {}
        }
    }
    None
}

/// `in srgb,#aabbcc 25%,#ddeeff`, the one form Pele generates. Anything else
/// (a color from the diagram's own styles) falls back to its first color.
fn color_mix(args: &str) -> String {
    let mut parts = args.split(',').map(str::trim).skip(1);
    let first = parts.next().unwrap_or_default();
    let second = parts.next().unwrap_or_default();
    let (color, percent) = first.rsplit_once(' ').unwrap_or((first, "50%"));
    let amount = percent.trim_end_matches('%').parse::<f32>().ok();
    match (parse_hex(color), parse_hex(second), amount) {
        (Some(a), Some(b), Some(amount)) => hex(mix(a, b, amount / 100.)),
        _ => color.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALETTE: Palette = Palette {
        background: 0xffffff,
        foreground: 0x000000,
        accent: 0x0000ff,
    };

    #[test]
    fn renders_every_common_diagram_to_plain_svg() {
        let sources = [
            "flowchart LR\n A[Start] --> B{Choice}\n B -->|yes| C[(DB)]\n subgraph S\n subgraph T\n C --> D\n end\n end\n",
            "sequenceDiagram\n A->>B: hi\n B-->>A: yo\n Note over A,B: é\n",
            "classDiagram\n class A { +int x }\n A <|-- B\n",
            "stateDiagram-v2\n [*] --> S\n S --> [*]\n",
            "erDiagram\n U ||--o{ O : places\n",
            "gantt\n title G\n dateFormat YYYY-MM-DD\n section S\n T :a1, 2026-01-01, 30d\n",
            "pie title P\n \"a\" : 3\n \"b\" : 5\n",
            "mindmap\n root\n  a\n  b\n",
            "gitGraph\n commit\n branch d\n commit\n",
            "timeline\n 2020 : a\n 2021 : b\n",
            "journey\n title J\n section S\n  T: 5: Me\n",
            "xychart-beta\n x-axis [a, b]\n y-axis 0 --> 9\n bar [1, 2]\n",
        ];
        for source in sources {
            let diagram = render(source, Some(720.)).unwrap_or_else(|e| panic!("{source}: {e}"));
            assert!(diagram.width > 0. && diagram.height > 0., "{source}");
            let svg = flatten(&diagram.svg, &PALETTE);
            for leftover in ["var(", "color-mix(", "--_", "--pele", "rx:"] {
                assert!(!svg.contains(leftover), "{leftover} in {svg}");
            }
        }
    }

    #[test]
    fn long_diagrams_turn_vertical_instead_of_overflowing() {
        let mut source = String::from("flowchart LR\n");
        for i in 0..14 {
            source += &format!(
                " N{i}[Node number {i}] --> N{}[Node number {}]\n",
                i + 1,
                i + 1
            );
        }
        for width in [362., 720., 920.] {
            let diagram = render(&source, Some(width)).unwrap();
            assert!(diagram.width <= width, "{} at {width}", diagram.width);
        }
    }

    #[test]
    fn natural_layout_ignores_any_width() {
        let mut source = String::from("flowchart LR\n");
        for i in 0..14 {
            source += &format!(" N{i}[Node {i}] --> N{}[Node {}]\n", i + 1, i + 1);
        }
        let diagram = render(&source, None).unwrap();
        assert!(diagram.width > 10. * diagram.height, "{diagram:?}");
    }

    #[test]
    fn crop_reframes_the_root_and_paints_a_background() {
        let svg = r##"<svg class="pele" viewBox="0 0 100 50" width="100" height="50"><text>a</text></svg>"##;
        let region = Rect {
            x: 10.,
            y: 5.,
            width: 20.,
            height: 10.,
        };
        assert_eq!(
            crop(svg, &region, 4., 0xffffff).unwrap(),
            r##"<svg class="pele" viewBox="10 5 20 10" width="80" height="40"><rect x="10" y="5" width="20" height="10" fill="#ffffff"/><text>a</text></svg>"##,
        );
    }

    #[test]
    fn diagrams_that_fit_keep_their_direction() {
        let diagram = render("flowchart LR\n A --> B\n", Some(720.)).unwrap();
        assert!(diagram.width > diagram.height, "{diagram:?}");
    }

    #[test]
    fn reports_syntax_errors_readably() {
        let error = render("flowchart nonsense ((( -->", Some(720.)).unwrap_err();
        assert!(error.contains("line 1") && !error.contains('\n'), "{error}");
    }

    #[test]
    fn links_are_dropped() {
        let source = "flowchart LR\n A --> B\n click A \"https://example.com\"\n";
        assert!(
            !render(source, Some(720.))
                .unwrap()
                .svg
                .contains("example.com")
        );
    }

    #[test]
    fn colors_come_from_the_palette() {
        let svg = r##"<svg style="--_fg:var(--pele-fg,#111);--_q:var(--pele-series-1,#4c78a8);color:var(--_fg)" fill="var(--_q)"><text>var(--_fg)</text></svg>"##;
        assert_eq!(
            flatten(svg, &PALETTE),
            r##"<svg style="color:#000000" fill="#4c78a8"><text>var(--_fg)</text></svg>"##,
        );
    }

    #[test]
    fn nested_mixes_and_radii_are_resolved() {
        let svg = r##"<svg style="--_a:var(--pele-bg,#fff);--_bg:var(--pele-fg,#000);--_r:var(--pele-radius,4px)"><rect rx="9" fill="color-mix(in srgb,var(--_a) 25%,var(--_bg))" style="rx:min(var(--_r),2.5px)"/></svg>"##;
        assert_eq!(
            flatten(svg, &PALETTE),
            r##"<svg><rect fill="#404040" rx="2.5"/></svg>"##,
        );
    }

    #[test]
    fn quoted_fonts_survive_style_rewriting() {
        let svg = r##"<svg style="--_x:1;font-family:&quot;A B&quot;,serif;fill:red"></svg>"##;
        assert_eq!(
            flatten(svg, &PALETTE),
            r##"<svg style="font-family:&quot;A B&quot;,serif;fill:red"></svg>"##,
        );
    }

    #[test]
    fn mixes_colors_and_expands_short_hex() {
        assert_eq!(mix(0xffffff, 0x000000, 0.5), 0x808080);
        assert_eq!(parse_hex("#fa0"), Some(0xffaa00));
    }
}
