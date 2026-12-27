//! Where an agent wants a widget, in the words people use: a display by its short name, and a
//! corner instead of a cell. Both become what a patch takes before it is checked.

use anyhow::{Context, Result, bail, ensure};
use glaze_widgets::layout::Layout;
use serde_json::{Value, json};

pub struct Screen {
    pub device: String,
    pub main: bool,
    /// How many cells its grid has, across and down.
    pub cells: [u32; 2],
}

/// A widget while the operations are gone through, one after the other.
struct Placed {
    instance: String,
    device: String,
    cell: [u32; 2],
    size: [u32; 2],
}

/// `usual` is the size a kind of widget has unless told.
pub fn settle(ops: &mut [Value], screens: &[Screen], layout: &Layout, usual: impl Fn(&str) -> Option<[u32; 2]>) -> Result<()> {
    let main = screens.iter().find(|s| s.main).or(screens.first());
    let mut placed: Vec<_> = layout
        .instances
        .iter()
        .map(|i| Placed { instance: i.instance.clone(), device: i.monitor.clone(), cell: i.cell, size: i.size })
        .collect();
    for op in ops {
        if let Some(asked) = op["monitor"].as_str() {
            // One that is not connected now keeps the name it was given.
            if let Some(screen) = screens.iter().find(|s| glaze_agent::is_display(&s.device, s.main, asked)) {
                op["monitor"] = json!(screen.device);
            }
        }
        let kind = op["op"].as_str().unwrap_or_default().to_owned();
        let instance = op["instance"].as_str().unwrap_or_default().to_owned();
        let at = op.as_object_mut().and_then(|op| op.remove("at"));
        // New ones have no name yet.
        let before = placed.iter().position(|p| !instance.is_empty() && p.instance == instance).map(|i| placed.remove(i));
        let adds = kind == "widget_add";
        if !adds && kind != "widget_move" {
            ensure!(at.is_none(), "{kind} does not take `at`.");
            placed.extend(before.filter(|_| kind != "widget_remove"));
            continue;
        }
        let size = pair(&op["size"]).or(before.as_ref().map(|p| p.size)).or_else(|| usual(op["widget"].as_str()?));
        let device = op["monitor"].as_str().map(str::to_owned).or(before.as_ref().map(|p| p.device.clone())).or(main.map(|s| s.device.clone()));
        // What is missing or wrong here is the patch's to say.
        let (Some(size), Some(device)) = (size, device) else { continue };
        // Away from the desktop's icons, which come from the left.
        let at = at.or_else(|| (adds && op["cell"].is_null()).then(|| json!("top right")));
        if let Some(at) = at {
            ensure!(op["cell"].is_null(), "Give `at` or `cell`, not both.");
            let screen = screens.iter().find(|s| s.device == device).context("That display is not connected.")?;
            let at = at.as_str().unwrap_or_default();
            let cell = corner(screen, at, size, &placed)?.with_context(|| format!("There is no room left for it at the {at}."))?;
            op["cell"] = json!(cell);
            op["monitor"] = json!(device);
        }
        if let Some(cell) = pair(&op["cell"]).or(before.map(|p| p.cell)) {
            placed.push(Placed { instance, device, cell, size });
        }
    }
    Ok(())
}

fn pair(value: &Value) -> Option<[u32; 2]> {
    serde_json::from_value(value.clone()).ok()
}

/// The free place nearest to a corner: along the side first, as widgets are stacked.
fn corner(screen: &Screen, at: &str, [w, h]: [u32; 2], placed: &[Placed]) -> Result<Option<[u32; 2]>> {
    let (bottom, right) = match at {
        "top left" => (false, false),
        "top right" => (false, true),
        "bottom left" => (true, false),
        "bottom right" => (true, true),
        other => bail!("`at` is top left, top right, bottom left or bottom right, not {other:?}."),
    };
    let [across, down] = screen.cells;
    let (Some(columns), Some(rows)) = (across.checked_sub(w), down.checked_sub(h)) else { return Ok(None) };
    let free = |x: u32, y: u32| {
        placed.iter().filter(|p| p.device == screen.device).all(|p| {
            x + w <= p.cell[0] || p.cell[0] + p.size[0] <= x || y + h <= p.cell[1] || p.cell[1] + p.size[1] <= y
        })
    };
    let from = |far: bool, last: u32, step: u32| if far { last - step } else { step };
    Ok((0..=columns)
        .flat_map(|x| (0..=rows).map(move |y| (x, y)))
        .map(|(x, y)| [from(right, columns, x), from(bottom, rows, y)])
        .find(|&[x, y]| free(x, y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_and_short_names_become_cells_and_devices() {
        let screen = |device: &str, main| Screen { device: device.into(), main, cells: [48, 26] };
        let screens = [screen(r"\\.\DISPLAY1", true), screen(r"\\.\DISPLAY2", false)];
        let layout: Layout = serde_json::from_value(json!({"version": 1, "instances": [
            {"instance": "todo-1", "widget": "todo", "monitor": r"\\.\DISPLAY1", "cell": [44, 0], "size": [4, 6]},
        ]}))
        .unwrap();
        let go = |ops: Value| -> Result<Vec<Value>> {
            let mut ops = ops.as_array().unwrap().clone();
            settle(&mut ops, &screens, &layout, |kind| (kind != "nothing").then_some([6, 4]))?;
            Ok(ops)
        };
        // Below what is there, then below each other; the other display is empty.
        let ops = go(json!([
            {"op": "widget_add", "widget": "clock"},
            {"op": "widget_add", "widget": "weather", "monitor": "main", "at": "top right"},
            {"op": "widget_add", "widget": "clock", "monitor": "2", "at": "bottom left"},
            {"op": "widget_move", "instance": "todo-1", "monitor": "DISPLAY2", "at": "top right"},
            {"op": "widget_add", "widget": "timer", "monitor": "DISPLAY1", "at": "top right", "size": [2, 2]},
        ]))
        .unwrap();
        let cells: Vec<_> = ops.iter().map(|op| (op["monitor"].as_str().unwrap(), op["cell"].clone())).collect();
        assert_eq!(cells, [
            (r"\\.\DISPLAY1", json!([42, 6])),
            (r"\\.\DISPLAY1", json!([42, 10])),
            (r"\\.\DISPLAY2", json!([0, 22])),
            (r"\\.\DISPLAY2", json!([44, 0])),
            (r"\\.\DISPLAY1", json!([46, 0])),
        ]);
        assert!(ops.iter().all(|op| op.get("at").is_none()), "a patch does not know it");
        assert!(go(json!([{"op": "widget_add", "widget": "clock", "at": "middle"}])).is_err());
        assert!(go(json!([{"op": "widget_add", "widget": "clock", "at": "top left", "size": [60, 4]}])).is_err());
    }
}
