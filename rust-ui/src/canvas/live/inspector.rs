//! The editor and simulator share one index of the validated wiring snapshot.
//! Direct nets are distinct from the device that a digital plan drives through a resistor.
//!
//! Submodules: `diagnostics`, `row`, `widgets`, `panel` and `rows`.
use super::*;
mod diagnostics;
mod panel;
mod row;
mod rows;
mod widgets;
use crate::{run::analyzer::Analyzer, shell::item, theme::context_menu};
use embedded_lab::desktop::Signal;
use row::*;
use widgets::*;

const DIM: Color32 = rgb(0x767980);
const ROW_HOVER: Color32 = rgb(0x25272b);
const ROW_SELECTED: Color32 = rgb(0x1f2d3c);
const BTN_BG: Color32 = rgb(0x25262a);
const BTN_HOVER: Color32 = rgb(0x323439);
const SOFT_BORDER: Color32 = rgb(0x2a2c30);
const ROW_H: f32 = 28.;

const MAIN_GROUPS: usize = 4;
const GROUPS: [&str; 7] = [
    "Analog inputs",
    "Digital inputs",
    "Outputs",
    "Other connections",
    "Power & ground",
    "Internal nets",
    "Unwired pins",
];
const ADC: usize = 0;
const INPUT: usize = 1;
const OUTPUT: usize = 2;
const OTHER: usize = 3;
const POWER: usize = 4;
const NET: usize = 5;
const UNUSED: usize = 6;

pub(crate) struct Inspector {
    rows: Vec<Row>,
    query: String,
    filter: usize,
    issues: Vec<diagnostics::Issue>,
    selected: Option<usize>,
    hovered: Option<usize>,
    reveal: bool,
    collapsed: [bool; MAIN_GROUPS],
    show_plumbing: bool,
    show_unwired: bool,
    pub(crate) locate: Option<Pos2>,
}

impl Default for Inspector {
    fn default() -> Self {
        Self {
            rows: vec![],
            query: String::new(),
            filter: 0,
            issues: vec![],
            selected: None,
            hovered: None,
            reveal: false,
            collapsed: [false; MAIN_GROUPS],
            show_plumbing: false,
            show_unwired: false,
            locate: None,
        }
    }
}

impl Inspector {
    pub(crate) fn new(info: &Value) -> Self {
        let mut this = Self::default();
        this.refresh(info);
        this
    }

    pub(crate) fn refresh(&mut self, info: &Value) {
        let items = Item::list(info);
        self.clear();
        self.rows.clear();
        let nets: Vec<Vec<String>> = info["nets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|net| net.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect())
            .collect();
        for name in info["pins"]["uno"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let pin = format!("uno.{name}");
            let ends = nets.iter().find(|n| n.contains(&pin)).cloned().unwrap_or_default();
            self.rows.push(Row::new(info, &pin, ends, &items));
        }
        for net in nets {
            if let Some(pin) = net.first().cloned()
                && !net.iter().any(|p| p.starts_with("uno."))
            {
                self.rows.push(Row::new(info, &pin, net, &[]));
            }
        }
        self.issues = diagnostics::inspect(info, &self.rows);
        self.rows.sort_by_key(|r| {
            (
                r.group,
                r.pin.starts_with("uno.D"),
                r.pin.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<usize>().unwrap_or_default(),
            )
        });
    }

    pub(super) fn begin_live(&mut self) {
        self.query.clear();
        self.filter = 0;
    }

    pub(crate) fn clear(&mut self) {
        self.hovered = None;
        self.selected = None;
        self.reveal = false;
        self.locate = None;
    }

    fn reveal(&mut self, index: Option<usize>) {
        self.selected = index;
        if index.is_some() {
            self.reveal = true;
            self.filter = 0;
            self.query.clear();
        }
    }

    pub(super) fn reveal_part(&mut self, id: &str) {
        self.reveal(
            self.rows
                .iter()
                .position(|r| r.devices.iter().any(|d| part(d) == id))
                .or_else(|| self.rows.iter().position(|r| r.ends.iter().any(|p| part(p) == id))),
        );
    }
}

impl Canvas {
    pub fn locating(&self) -> bool {
        self.inspector.locate.is_some()
    }

    pub fn clear_inspection(&mut self) -> bool {
        let active =
            self.inspector_visible && (self.inspector.selected.is_some() || !self.inspector.query.is_empty());
        if active {
            self.inspector.clear();
            self.inspector.query.clear();
            self.live.selected = None;
        }
        active
    }

    pub(in crate::canvas) fn inspection_seed(&self) -> Option<&str> {
        if !self.inspector_visible {
            return None;
        }
        let i = self.inspector.hovered.or(self.inspector.selected)?;
        Some(&self.inspector.rows[i].pin)
    }

    pub(in crate::canvas) fn pin_outline(&self, p: &Painter, view: paint::View) {
        if let Some(pin) = self.inspection_seed()
            && let Some((at, _)) = self.diagram.pins.get(pin)
        {
            if self.live.editor.is_none()
                && let Some(i) = self.inspector.hovered.or(self.inspector.selected)
            {
                for id in &self.inspector.rows[i].devices {
                    if let Some(device) = self.diagram.parts.get(part(id)) {
                        p.rect_stroke(
                            view.rect(device.body()).expand(4.),
                            4.,
                            Stroke::new(1.5_f32, FOCUS),
                            StrokeKind::Outside,
                        );
                    }
                }
            }
            p.circle_stroke(view.point(*at), (7. * view.z).max(6.), Stroke::new(2_f32, FOCUS));
        }
    }

    pub(in crate::canvas) fn inspect_at(&mut self, pt: Pos2, z: f32, running: bool) {
        // A click never opens the inspector: the user may be at work on something else.
        if !running && !self.inspector_visible {
            self.inspector.clear();
            self.live.selected = None;
            return;
        }
        if let Some(pin) = self.diagram.hit(pt) {
            self.inspector.reveal(
                self.inspector
                    .rows
                    .iter()
                    .position(|r| r.pin == pin)
                    .or_else(|| self.inspector.rows.iter().position(|r| r.ends.contains(&pin))),
            );
        } else if let Some(id) = self.diagram.body(pt) {
            if id == "uno" {
                return;
            }
            self.inspector.reveal_part(&id);
        } else if let Some(end) = trace::wire_at(self, pt, z) {
            let index = self.inspector.rows.iter().position(|r| r.ends.iter().any(|p| p == end));
            self.inspector.reveal(index);
        } else {
            self.inspector.clear();
            self.live.selected = None;
        }
        if running {
            self.live.selected = self.inspector.selected.and_then(|i| {
                let row = &self.inspector.rows[i];
                self.live.items.iter().position(|it| row.names(it)).or_else(|| {
                    self.live.selected.filter(|&n| row.ends.iter().any(|p| part(p) == self.live.items[n].part))
                })
            });
        }
    }

    fn row_target(&self, row: &Row) -> Option<Pos2> {
        let device = row.devices.first().or_else(|| (row.group == NET).then(|| row.ends.first()).flatten());
        device
            .and_then(|d| self.diagram.parts.get(part(d)))
            .map(|p| p.mid)
            .or_else(|| self.diagram.pins.get(&row.pin).map(|v| v.0))
            .or_else(|| {
                let name = row.pin.strip_prefix("uno.")?;
                let alias = self.info["pin_aliases"][name].as_str();
                alias
                    .and_then(|a| self.diagram.pins.get(&format!("uno.{a}")).map(|v| v.0))
                    .or_else(|| self.diagram.parts.get("uno").map(|p| p.mid))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_hit_and_row_highlight_follow_the_direct_wire_only() {
        let g = serde_json::from_str(include_str!("../../../../fixtures/multi.json")).unwrap();
        let mut canvas = Canvas::load(&g).unwrap();
        while canvas.routes.advance(&canvas.diagram) {}
        canvas.inspector_visible = true;
        let i = canvas.diagram.wires.iter().position(|w| w.iter().any(|end| end == "uno.D13")).unwrap();
        let pt = canvas.routes.paths[i]
            .windows(2)
            .map(|s| s[0].lerp(s[1], 0.5))
            .find(|&p| trace::wire_at(&canvas, p, 1.).is_some())
            .unwrap();
        canvas.inspect_at(pt, 1., false);
        assert_eq!(canvas.inspection_seed(), Some("uno.D13"));
        let row = &canvas.inspector.rows[canvas.inspector.selected.unwrap()];
        assert!(row.ends.iter().any(|p| p == "r1.1"));
        assert!(!row.ends.iter().any(|p| p == "red.A"));
        assert_eq!(row.devices, ["red"]);
        let mut trace = trace::Trace::default();
        for step in 0..100 {
            let input = RawInput { time: Some(f64::from(step) / 100.), ..Default::default() };
            let _ = Context::default().run(input, |ctx| trace.update(ctx, &canvas, None, 1.));
        }
        assert_eq!((trace.glow("r1.1"), trace.glow("red.A")), (1., 0.));
        assert!(canvas.clear_inspection());
        assert!(canvas.inspection_seed().is_none());
    }

    #[test]
    fn fixed_kit_requires_a_complete_graph_before_showing_modes() {
        let mut g: Value = serde_json::from_str(include_str!("../../../../fixtures/button.json")).unwrap();
        let complete = Canvas::load(&g).unwrap();
        assert_eq!(complete.inspector.rows[0].detail, "INPUT · external pull-up, active-low");
        assert_eq!(complete.inspector.rows[1].devices, ["led"]);
        g["wires"] = json!([]);
        let incomplete = Canvas::load(&g).unwrap();
        assert!(incomplete.inspector.rows.iter().all(|r| r.mode.is_empty()));
    }

    #[test]
    fn invalid_wiring_never_displays_a_sampled_level() {
        let g = json!({"version":2,"parts":{"uno":"Uno Rev3","led":"LED"},"layout":{"uno":[0,0],"led":[210,0]},"wires":[["led.A","uno.D4"]]});
        let canvas = Canvas::load(&g).unwrap();
        assert!(canvas.info["issue"].is_string());
        let d4 = canvas.inspector.rows.iter().find(|r| r.pin == "uno.D4").unwrap();
        assert_eq!(d4.title, "led");
        assert_eq!(d4.group, OTHER);
        assert_eq!(d4.digital_reading(Sample { ready: true, levels: 16, outputs: 16, adc_mv: None }).0, "");
    }
}
