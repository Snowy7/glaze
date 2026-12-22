//! Makes a wallpaper without a window, for an agent (`agent.rs`): the page's own draft, engine
//! and save, so what comes out is a wallpaper the page opens too.
use super::*;
use crate::describe::{self, Wallpaper};
use anyhow::ensure;

pub struct Made {
    pub dir: PathBuf,
    /// The engine's picture of it, a JPEG.
    pub picture: Vec<u8>,
    /// What the engine says is wrong in one that does run.
    pub problems: Vec<String>,
    pub cost: String,
    /// A copy of the one it was saved over.
    pub before: Option<PathBuf>,
}

/// How long the first picture may take: shaders compile first, on a slow PC and for a while.
const PATIENCE: Duration = Duration::from_secs(25);
/// Moving wallpapers are looked at once they have got going: rain needs a moment to fall.
const RUN_IN: Duration = Duration::from_millis(2500);

/// Makes `made`, starting `from` a wallpaper of the library or from nothing. Without `layers`,
/// those it started from stay as they are. `replace` saves over the one it started from.
pub fn make(app: &mut App, from: Option<usize>, made: &Wallpaper, layers: bool, replace: bool) -> Result<Made> {
    begin(app, from)?;
    let result = finish(app, made, layers, replace);
    close(app);
    result
}

fn finish(app: &mut App, made: &Wallpaper, layers: bool, replace: bool) -> Result<Made> {
    let editor = active(app).context("no draft")?;
    let (dir, own) = (editor.dir.clone(), editor.origin.clone().filter(|_| replace));
    ensure!(own.is_some() || !replace, "Only a composition of the person's own can be saved over. Leave `replace` out to make a new one.");
    made.refuse(&editor.effects, &super::layers(app))?;
    let mut ops = describe::wallpaper_ops(app, made)?;
    if !layers {
        ops.retain(|op| op.path != "/wallpaper/layers");
    }
    app.docs.edit("Made", &ops)?;
    package_effects(app)?;
    let picture = picture(app)?;
    let mut problems = Vec::new();
    engine_errors(&dir, &mut problems);

    let root = glaze_config::user_themes_dir()?;
    let before = own.as_ref().map(|own| -> Result<_> {
        let copy = crate::library::duplicate_into(&root, own)?;
        // Undoing puts it back in the place of what is made now, so it keeps its own name.
        std::fs::copy(own.join("theme.json"), copy.join("theme.json"))?;
        Ok(copy)
    }).transpose()?;
    let saved = match &own {
        Some(own) => storage::save_in_place(app, &root, own),
        None => storage::publish(app, &root),
    };
    if saved.is_err() && let Some(copy) = &before {
        // Made a moment ago, for nothing.
        let _ = std::fs::remove_dir_all(copy);
    }
    Ok(Made {
        dir: saved?,
        picture,
        problems: problems.into_iter().map(|d| format!("line {}: {}", d.line, d.message)).collect(),
        cost: cost_line(app),
        before,
    })
}

/// What the engine draws for the draft. It stays in the folder as the wallpaper's own picture.
fn picture(app: &mut App) -> Result<Vec<u8>> {
    let run_in = if moves(app) { RUN_IN } else { Duration::ZERO };
    let editor = state(app);
    let path = editor.dir.join("preview.jpg");
    // One it started from may have brought its own.
    let _ = std::fs::remove_file(&path);
    let started = Instant::now();
    let mut seen = None;
    loop {
        editor.preview.tick(&editor.dir);
        if let Some(error) = &editor.preview.error {
            bail!("It does not run, so nothing was saved: {error}");
        }
        if path.is_file() && seen.get_or_insert_with(Instant::now).elapsed() >= run_in {
            editor.preview.stop();
            return Ok(std::fs::read(&path)?);
        }
        ensure!(started.elapsed() < PATIENCE + run_in, "The engine drew nothing of it in {} seconds, so nothing was saved.", PATIENCE.as_secs());
        std::thread::sleep(Duration::from_millis(100));
    }
}
