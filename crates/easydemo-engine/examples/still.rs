//! Render stills of a project with style overrides:
//! `cargo run --release -p easydemo-engine --example still -- DIR HEIGHT OUT.png SECONDS '{"camera":{"layout":"split"}}' [OUT SECONDS JSON]…`

use easydemo_core::project::Project;

fn merge(a: &mut serde_json::Value, b: &serde_json::Value) {
    match (a, b) {
        (serde_json::Value::Object(a), serde_json::Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k.clone()).or_insert(serde_json::Value::Null), v);
            }
        }
        (a, b) => *a = b.clone(),
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::path::Path::new(&args[0]);
    let height: u32 = args[1].parse()?;
    for job in args[2..].chunks(3) {
        let mut project = Project::load(dir)?;
        let mut style = serde_json::to_value(&project.style)?;
        merge(&mut style, &serde_json::from_str(&job[2])?);
        project.style = serde_json::from_value(style)?;
        easydemo_engine::export::render_png(dir, &project, job[1].parse()?, height, std::path::Path::new(&job[0]))?;
    }
    Ok(())
}
