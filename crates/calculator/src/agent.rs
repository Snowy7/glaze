use anyhow::{Result, ensure};
use glaze_agent::{Answer, Call, SoFar};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Calculate {
    expression: String,
}

pub fn answer(call: &Call, _: SoFar) -> Result<Answer> {
    ensure!(call.tool == "calculate", "Unknown Calculator tool.");
    let Calculate { expression } = call.read()?;
    if expression
        .lines()
        .next()
        .is_some_and(|s| s.split_once('=').is_some_and(|(lhs, _)| lhs.trim() == "y"))
        && expression.contains('x')
    {
        return crate::graph::inspect(&expression);
    }
    if expression.contains(['\n', '='])
        || expression.contains(" from today")
        || expression.contains(" min")
    {
        let lines = expression.lines().map(str::to_owned).collect::<Vec<_>>();
        ensure!(lines.len() <= 500, "Use up to 500 lines.");
        let format = crate::engine::Format::default();
        let solve = |rates: Option<&crate::engine::Rates>| {
            crate::sheet::solve(&lines, &format, rates, crate::sheet::today())
        };
        let mut result = solve(None);
        let rates = if result.money {
            Some(crate::engine::Rates::load(false)?)
        } else {
            None
        };
        if rates.is_some() {
            result = solve(rates.as_ref())
        }
        return Ok(
            serde_json::json!({"answers":result.answers,"rates_date":rates.map(|r|r.date())})
                .into(),
        );
    }
    let answer = crate::engine::calculate(&expression)?;
    Ok(serde_json::json!({"answer": answer}).into())
}
