//! Turns a 2D scene into one Glaze shader: its layers from the bottom up, each drawn from its
//! picture through its effects, with the scene's parallax and an even field of sprites for each
//! particle system. The effects are Glaze's own, set by the scene's numbers; what has no
//! counterpart is left out and named in [`Scene::missing`].

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value};

use crate::effects::{self, Effect, Mask};
use crate::package::Files;
use crate::texture::{self, Content, Pixels, Texture};
use crate::values::{Values, list};

const HELPERS: &str = include_str!("shaders.wgsl");
/// A shader theme's textures: one for each odd binding up to 29.
const MOST_IMAGES: usize = 15;
/// Masks are kept this wide and high, three to a picture.
const MASK: u32 = 1024;
/// Layers that change all below them draw it once more each; more than these would be slow.
const MOST_COMPOSED: usize = 3;
/// The most frames of an animation the shader lists.
const MOST_FRAMES: usize = 256;

#[derive(Debug)]
pub struct Scene {
    pub code: String,
    /// The pictures at bindings 1, 3, 5…: file names and what is in them.
    pub images: Vec<(String, Vec<u8>)>,
    /// The scene is a film: its mp4, shown in place of the shader.
    pub film: Option<Vec<u8>>,
    pub fps: u32,
    pub missing: BTreeSet<String>,
    /// The properties it is tied to.
    pub used: BTreeSet<String>,
}

/// Where an object stands, in scene units with up positive.
#[derive(Clone, Copy)]
struct Place {
    at: [f32; 2],
    scale: [f32; 2],
    angle: f32,
}

impl Place {
    /// A place given from `parent`'s, in the scene.
    fn on(self, parent: Place) -> Place {
        let [x, y] = turned([self.at[0] * parent.scale[0], self.at[1] * parent.scale[1]], parent.angle);
        Place {
            at: [parent.at[0] + x, parent.at[1] + y],
            scale: [self.scale[0] * parent.scale[0], self.scale[1] * parent.scale[1]],
            angle: self.angle + parent.angle,
        }
    }
}

fn turned([x, y]: [f32; 2], angle: f32) -> [f32; 2] {
    let (sin, cos) = angle.sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

enum Paint {
    /// The picture of this number.
    Texture(usize),
    Solid,
    /// What lies below it.
    Below,
    Particles(Particles),
}

struct Layer {
    place: Place,
    /// Its sides with the scale in them; negative ones are mirrored.
    size: [f32; 2],
    /// How far it follows the mouse, in parts of the scene.
    lean: [f32; 2],
    color: [f32; 3],
    alpha: f32,
    /// How it lies on what is below: Wallpaper Engine's number, or [`COVERS`].
    blend: i64,
    paint: Paint,
    effects: Vec<Effect>,
}

/// Its alpha isn't looked at.
const COVERS: i64 = -1;
const ADDS: i64 = 9;

/// A particle system as an even field of sprites that move, fade and come back.
struct Particles {
    /// Half the sides of where they can be, around the layer's place.
    region: [f32; 2],
    count: f32,
    life: f32,
    speed: [f32; 2],
    smallest: f32,
    drifts: bool,
    turns: bool,
    fade: [f32; 2],
    colors: [[f32; 3]; 2],
    texture: Option<usize>,
}

struct Builder<'a> {
    files: &'a Files,
    values: &'a Values,
    textures: Vec<Texture>,
    /// Texture names already looked at; `None` for those that can't be read.
    known: HashMap<String, Option<usize>>,
    missing: BTreeSet<String>,
}

pub fn build(files: &Files, scene: &Value, properties: Map<String, Value>) -> Result<Scene> {
    let values = Values::new(properties);
    let mut made = draw(files, scene, &values)?;
    made.used = values.asked.take();
    Ok(made)
}

fn draw(files: &Files, scene: &Value, values: &Values) -> Result<Scene> {
    let general = &scene["general"];
    let projection = &general["orthogonalprojection"];
    if !projection.is_object() {
        bail!("it is a 3D scene, and only flat ones can be shown");
    }
    let mut builder = Builder { files, values, textures: Vec::new(), known: HashMap::new(), missing: BTreeSet::new() };
    let objects = scene["objects"].as_array().context("the scene has no layers")?;
    let canvas = builder.canvas(projection, objects);

    let mut layers = Vec::new();
    let mut places: HashMap<u64, Option<Place>> = HashMap::new();
    for object in objects {
        let mut place = values.flag(object, "visible", true).then(|| place(values, object));
        if let Some(parent) = object["parent"].as_u64() {
            // Below something hidden it is hidden too.
            place = place.zip(places.get(&parent).copied().flatten()).map(|(place, parent)| place.on(parent));
        }
        if let Some(id) = object["id"].as_u64() {
            places.insert(id, place);
        }
        if let Some(place) = place {
            layers.extend(builder.layer(object, place, canvas));
        }
    }
    for (key, name) in [("camerashake", "camera shake"), ("bloom", "bloom")] {
        if values.flag(general, key, false) {
            builder.missing.insert(name.to_owned());
        }
    }
    let amount = values.number(general, "cameraparallaxamount", 0.5) * values.number(general, "cameraparallaxmouseinfluence", 0.5);
    let parallax = if values.flag(general, "cameraparallax", false) { amount.clamp(0.0, 2.0) * 0.1 } else { 0.0 };
    for layer in &mut layers {
        layer.lean = layer.lean.map(|depth| depth.clamp(-4.0, 4.0) * parallax);
    }

    if let Some(film) = builder.film(&layers, canvas) {
        let above = layers.len() - 1;
        if above > 0 {
            builder.missing.insert("the layers over its film".to_owned());
        }
        return Ok(Scene { code: String::new(), images: Vec::new(), film: Some(film), fps: 30, missing: builder.missing, used: BTreeSet::new() });
    }
    builder.fit(&mut layers, canvas);
    if layers.is_empty() {
        bail!("nothing in it can be shown");
    }
    let clear = values.list(general, "clearcolor", [0.0; 3]);
    builder.write(&layers, canvas, clear)
}

fn place(values: &Values, object: &Value) -> Place {
    let [x, y] = values.list(object, "origin", [0.0; 2]);
    let [_, _, angle] = values.list(object, "angles", [0.0; 3]);
    Place { at: [x, y], scale: values.list(object, "scale", [1.0; 2]), angle }
}

impl Builder<'_> {
    /// The size of the scene: given, or its first picture's.
    fn canvas(&mut self, projection: &Value, objects: &[Value]) -> [f32; 2] {
        let given = ["width", "height"].map(|key| self.values.number(projection, key, 0.0));
        if given.iter().all(|side| *side >= 1.0) {
            return given;
        }
        let first = objects.iter().find_map(|object| {
            let size = self.values.list(object, "size", [0.0; 2]);
            size.iter().all(|side| *side >= 1.0).then_some(size)
        });
        first.unwrap_or([1920.0, 1080.0])
    }

    fn miss(&mut self, what: &str) {
        self.missing.insert(what.to_owned());
    }

    fn layer(&mut self, object: &Value, place: Place, canvas: [f32; 2]) -> Option<Layer> {
        for (key, name) in [("sound", "sound"), ("text", "text"), ("light", "lights"), ("model", "3D models")] {
            if !object[key].is_null() {
                self.miss(name);
                return None;
            }
        }
        if let Some(file) = object["particle"].as_str() {
            return match self.particles(object, file, place) {
                Ok(layer) => Some(layer),
                Err(e) => {
                    log::info!("workshop: {file}: {e:#}");
                    self.miss("some particles");
                    None
                }
            };
        }
        let model = object["image"].as_str()?;
        match self.picture(object, model, place, canvas) {
            Ok(layer) => layer,
            Err(e) => {
                log::info!("workshop: {model}: {e:#}");
                self.miss("some layers");
                None
            }
        }
    }

    fn picture(&mut self, object: &Value, model: &str, mut place: Place, canvas: [f32; 2]) -> Result<Option<Layer>> {
        let values = self.values;
        let stem = model.rsplit('/').next().unwrap_or(model).trim_end_matches(".json");
        let mut blend = values.number(object, "colorBlendMode", 0.0) as i64;
        let mut size = None;
        let paint = match stem {
            "composelayer" | "projectlayer" | "fullscreenlayer" => {
                if stem == "fullscreenlayer" {
                    place = Place { at: canvas.map(|side| side / 2.0), scale: [1.0; 2], angle: 0.0 };
                    size = Some(canvas);
                }
                Paint::Below
            }
            "solidlayer" => Paint::Solid,
            _ => {
                let model = self.files.json(model)?;
                if !model["puppet"].is_null() {
                    self.miss("puppet animation");
                }
                let material = self.files.json(model["material"].as_str().context("no material")?)?;
                let pass = &material["passes"][0];
                if blend == 0 {
                    blend = match pass["blending"].as_str() {
                        Some("additive") => ADDS,
                        Some("normal" | "disabled") => COVERS,
                        _ => 0,
                    };
                }
                if model["solidlayer"].as_bool() == Some(true) {
                    Paint::Solid
                } else {
                    let name = pass["textures"][0].as_str().context("no picture")?;
                    let texture = self.texture(name).with_context(|| format!("{name} can't be read"))?;
                    let own = ["width", "height"].map(|key| model[key].as_f64().unwrap_or(0.0) as f32);
                    size = Some(if own[0] > 0.0 && own[1] > 0.0 { own } else { self.textures[texture].size.map(|side| side as f32) });
                    Paint::Texture(texture)
                }
            }
        };
        let size = values.get(object, "size").and_then(list).or(size).unwrap_or(canvas);
        let size = [0, 1].map(|i| size[i] * place.scale[i]);
        if size.iter().any(|side| side.abs() < 0.5) {
            return Ok(None);
        }
        // `origin` is the middle, or the side or corner it is held by.
        let held = object["alignment"].as_str().unwrap_or("");
        let toward = |low: &str, high: &str| if held.contains(low) { 0.5 } else if held.contains(high) { -0.5 } else { 0.0 };
        let [x, y] = turned([toward("left", "right") * size[0].abs(), toward("bottom", "top") * size[1].abs()], place.angle);
        place.at = [place.at[0] + x, place.at[1] + y];

        let mut effects = Vec::new();
        for effect in object["effects"].as_array().into_iter().flatten() {
            if values.flag(effect, "visible", true) {
                match self.effect(effect, size) {
                    Ok(effect) => effects.push(effect),
                    Err(name) => self.miss(&format!("the {name} effect")),
                }
            }
        }
        if matches!(paint, Paint::Below) && effects.is_empty() {
            return Ok(None);
        }
        let brightness = values.number(object, "brightness", 1.0);
        Ok(Some(Layer {
            place,
            size,
            lean: values.list(object, "parallaxDepth", [0.0; 2]),
            color: values.list(object, "color", [1.0; 3]).map(|c| c * brightness),
            alpha: values.number(object, "alpha", 1.0).clamp(0.0, 1.0),
            blend,
            paint,
            effects,
        }))
    }

    /// One of a layer's effects, or the name of what can't be shown.
    fn effect(&mut self, effect: &Value, size: [f32; 2]) -> Result<Effect, String> {
        let file = effect["file"].as_str().unwrap_or("");
        // Its settings can lie in any of its passes; its masks lie in the first.
        let mut settings = Map::new();
        let mut combos = Map::new();
        for pass in effect["passes"].as_array().into_iter().flatten() {
            for (key, value) in pass["constantshadervalues"].as_object().into_iter().flatten() {
                settings.insert(effects::plain_key(key), self.values.plain(value).clone());
            }
            combos.extend(pass["combos"].as_object().cloned().unwrap_or_default());
        }
        let settings = effects::Settings { settings: Value::Object(settings), combos: Value::Object(combos), size };
        let textures = effect["passes"][0]["textures"].clone();
        let named = |at: usize| textures[at].as_str().map(str::to_owned);
        let mut read = |at: usize, channels: usize| -> Result<Option<Mask>, String> {
            let Some(texture) = named(at) else { return Ok(None) };
            let pixels = self.files.read(&format!("materials/{texture}.tex")).and_then(|bytes| texture::read(&bytes)?.pixels());
            pixels.map(|pixels| Some(Mask { pixels, channels })).map_err(|e| {
                log::info!("workshop: {texture}: {e:#}");
                effects::spoken(file)
            })
        };
        effects::make(&effects::name(file), &settings, &mut read)?.ok_or_else(|| effects::spoken(file))
    }

    /// The number of a texture, read once.
    fn texture(&mut self, name: &str) -> Option<usize> {
        if let Some(known) = self.known.get(name) {
            return *known;
        }
        let read = self.files.read(&format!("materials/{name}.tex")).and_then(|bytes| texture::read(&bytes));
        let found = read.inspect_err(|e| log::info!("workshop: {name}: {e:#}")).ok().map(|texture| {
            self.textures.push(texture);
            self.textures.len() - 1
        });
        self.known.insert(name.to_owned(), found);
        found
    }

    fn particles(&mut self, object: &Value, file: &str, place: Place) -> Result<Layer> {
        let values = self.values;
        let system = self.files.json(file)?;
        let over = &object["instanceoverride"];
        let times = |key: &str| values.number(over, key, 1.0).clamp(0.0, 100.0);
        let part = |list: &str, name: &str| system[list].as_array().and_then(|all| all.iter().find(|p| p["name"] == name));
        let range = |name: &str, or: [f32; 2]| part("initializer", name).map_or(or, |p| [values.number(p, "min", or[0]), values.number(p, "max", or[1])]);

        let emitter = system["emitter"].as_array().and_then(|all| all.first()).context("nothing sends them out")?;
        let renderer = system["renderer"][0]["name"].as_str().unwrap_or("sprite");
        if renderer.starts_with("rope") {
            bail!("ropes can't be drawn");
        }
        let life = range("lifetimerandom", [1.0, 1.0]);
        let life = ((life[0] + life[1]) / 2.0 * times("lifetime")).clamp(0.1, 600.0);
        let most = values.number(&system, "maxcount", 100.0) * times("count");
        let count = (values.number(emitter, "rate", 5.0) * times("rate") * life).min(most).clamp(0.0, 5_000.0);
        if count < 0.5 {
            bail!("there are none");
        }

        // How fast they go, on average and at most, along each axis.
        let part_speed = |key: &str| part("initializer", "velocityrandom").map_or([0.0; 2], |p| values.list(p, key, [0.0; 2]));
        let (low, high) = (part_speed("min"), part_speed("max"));
        let pull = part("operator", "movement").map_or([0.0; 2], |p| values.list(p, "gravity", [0.0; 2]));
        let pace = times("speed");
        let away = values.number(emitter, "speedmax", 0.0).abs();
        let speed = [0, 1].map(|i| ((low[i] + high[i]) / 2.0 + pull[i] * life / 2.0) * pace);
        let spread = [0, 1].map(|i| ((high[i] - low[i]).abs() / 2.0 + away) * pace);
        let reach: [f32; 2] = match values.get(emitter, "distancemax") {
            Some(value) => list(value).unwrap_or([0.0; 2]),
            None => [256.0; 2],
        };
        let region = [0, 1].map(|i| reach[i].abs() + (speed[i].abs() / 2.0 + spread[i] / 2.0) * life);
        let scale = place.scale.map(f32::abs);
        let from: [f32; 2] = values.list(emitter, "origin", [0.0; 2]);
        let middle = [0, 1].map(|i| (from[i] + speed[i] * life / 2.0) * place.scale[i]);
        let turned = turned(middle, place.angle);
        let place = Place { at: [place.at[0] + turned[0], place.at[1] + turned[1]], ..place };

        let sizes = range("sizerandom", [20.0, 20.0]).map(|size| (size * times("size") * scale[0]).clamp(0.5, 4_000.0));
        let largest = sizes[0].max(sizes[1]);
        let trail = renderer == "spritetrail";
        let speed = [speed[0] * scale[0], speed[1] * scale[1]];
        let fast = speed[0].hypot(speed[1]);
        let stretch = if trail { (values.number(&system["renderer"][0], "length", 0.05) * fast / largest).clamp(1.0, 40.0) } else { 1.0 };
        let shades = part("initializer", "colorrandom").map_or([[1.0; 3]; 2], |p| ["min", "max"].map(|key| values.list(p, key, [255.0; 3]).map(|c| c / 255.0)));
        let tint: [f32; 3] = values.list(over, "colorn", [1.0; 3]);
        let alphas = range("alpharandom", [1.0, 1.0]);
        let fade = part("operator", "alphafade").map_or([0.1; 2], |p| [values.number(p, "fadeintime", 0.1), 1.0 - values.number(p, "fadeouttime", 0.9).clamp(0.0, 1.0)]);

        let material = system["material"].as_str().and_then(|file| self.files.json(file).ok()).unwrap_or(Value::Null);
        let pass = &material["passes"][0];
        let texture = pass["textures"][0].as_str().and_then(|name| self.texture(name)).filter(|at| !matches!(self.textures[*at].content, Content::Video(_)));
        Ok(Layer {
            place,
            size: [largest * stretch, largest],
            lean: values.list(object, "parallaxDepth", [0.0; 2]),
            color: tint,
            alpha: ((alphas[0] + alphas[1]) / 2.0 * times("alpha")).clamp(0.0, 1.0),
            // The soft dots that stand in for a missing picture shine.
            blend: if texture.is_none() || pass["blending"] == "additive" { ADDS } else { 0 },
            effects: Vec::new(),
            paint: Paint::Particles(Particles {
                region: [region[0] * scale[0], region[1] * scale[1]],
                count,
                life,
                speed,
                smallest: sizes[0].min(sizes[1]) / largest,
                drifts: !trail && (spread[0] + spread[1] > 0.0 || part("initializer", "turbulentvelocityrandom").is_some()),
                turns: !trail && part("initializer", "rotationrandom").is_some(),
                fade: fade.map(|part| part.clamp(0.02, 1.0)),
                colors: shades,
                texture,
            }),
        })
    }

    /// The film a scene is made around, when one fills it. A film can't be a layer.
    fn film(&mut self, layers: &[Layer], canvas: [f32; 2]) -> Option<Vec<u8>> {
        let films = layers.iter().filter_map(|layer| match layer.paint {
            Paint::Texture(at) => Some((layer, &self.textures[at].content)),
            _ => None,
        });
        films
            .filter_map(|(layer, content)| match content {
                Content::Video(film) if (0..2).all(|i| layer.size[i].abs() >= canvas[i] * 0.8) => Some(film.clone()),
                _ => None,
            })
            .next()
    }

    /// Makes do with the textures a shader can have: plain layers that follow each other become
    /// one picture, then the smallest are left out.
    fn fit(&mut self, layers: &mut Vec<Layer>, canvas: [f32; 2]) {
        let films = layers.len();
        layers.retain(|layer| !matches!(layer.paint, Paint::Texture(at) if matches!(self.textures[at].content, Content::Video(_))));
        if layers.len() != films {
            self.miss("films inside the scene");
        }
        let mut composed = 0;
        layers.retain(|layer| {
            composed += usize::from(matches!(layer.paint, Paint::Below));
            !matches!(layer.paint, Paint::Below) || composed <= MOST_COMPOSED
        });
        if composed > MOST_COMPOSED {
            self.miss("some effects over the whole scene");
        }
        if images(layers) > MOST_IMAGES {
            self.flatten(layers, canvas);
        }
        while images(layers) > MOST_IMAGES {
            let area = |layer: &Layer| layer.size[0].abs() * layer.size[1].abs();
            let smallest = (0..layers.len())
                .filter(|&i| texture_of(&layers[i]).is_some() || !layers[i].effects.is_empty())
                .min_by(|&a, &b| area(&layers[a]).total_cmp(&area(&layers[b])));
            let Some(smallest) = smallest else { break };
            layers.remove(smallest);
            self.miss("some small layers");
        }
    }

    fn flatten(&mut self, layers: &mut Vec<Layer>, canvas: [f32; 2]) {
        let still = |layer: &Layer, textures: &[Texture]| {
            layer.effects.is_empty()
                && layer.blend <= 0
                && layer.lean == [0.0; 2]
                && match layer.paint {
                    Paint::Texture(at) => textures[at].frames.is_empty() && matches!(textures[at].content, Content::Pixels(_) | Content::Picture("png", _)),
                    Paint::Solid => true,
                    _ => false,
                }
        };
        let mut start = 0;
        while start < layers.len() {
            let run = layers[start..].iter().take_while(|layer| still(layer, &self.textures)).count();
            if run > 1 {
                let picture = self.together(&layers[start..start + run], canvas);
                let size = picture.size;
                self.textures.push(Texture { size, used: [1.0; 2], content: Content::Pixels(picture), frames: Vec::new() });
                let whole = Layer {
                    place: Place { at: canvas.map(|side| side / 2.0), scale: [1.0; 2], angle: 0.0 },
                    size: canvas,
                    lean: [0.0; 2],
                    color: [1.0; 3],
                    alpha: 1.0,
                    blend: 0,
                    paint: Paint::Texture(self.textures.len() - 1),
                    effects: Vec::new(),
                };
                layers.splice(start..start + run, [whole]);
            }
            start += 1;
        }
    }

    /// `layers` drawn over each other here, once.
    fn together(&self, layers: &[Layer], canvas: [f32; 2]) -> Pixels {
        let size = canvas.map(|side| side.clamp(1.0, 7_680.0) as u32);
        // Red, green and blue times alpha, then alpha.
        let mut sum = vec![[0.0f32; 4]; (size[0] * size[1]) as usize];
        for layer in layers {
            let source = match layer.paint {
                Paint::Texture(at) => match self.textures[at].clone().pixels() {
                    Ok(pixels) => Some(pixels),
                    Err(_) => continue,
                },
                _ => None,
            };
            let reach = (layer.size[0].hypot(layer.size[1])) / 2.0;
            let rows = |low: f32, high: f32, side: u32| (low.max(0.0) as u32).min(side)..(high.max(0.0).ceil() as u32).min(side);
            let [cx, cy] = [layer.place.at[0], canvas[1] - layer.place.at[1]];
            for y in rows(cy - reach, cy + reach, size[1]) {
                for x in rows(cx - reach, cx + reach, size[0]) {
                    let v = turned([x as f32 + 0.5 - cx, cy - (y as f32 + 0.5)], -layer.place.angle);
                    let uv = [v[0] / layer.size[0] + 0.5, 0.5 - v[1] / layer.size[1]];
                    if uv.iter().any(|at| !(0.0..1.0).contains(at)) {
                        continue;
                    }
                    let mut color = source.as_ref().map_or([1.0; 4], |pixels| pixels.at(uv));
                    if layer.blend == COVERS {
                        color[3] = 1.0;
                    }
                    color[3] *= layer.alpha;
                    let under = &mut sum[(y * size[0] + x) as usize];
                    for i in 0..3 {
                        under[i] = under[i] * (1.0 - color[3]) + (color[i] * layer.color[i]).min(1.0) * color[3];
                    }
                    under[3] = under[3] * (1.0 - color[3]) + color[3];
                }
            }
        }
        let rgba = sum.iter().flat_map(|&[r, g, b, a]| [r, g, b].map(|c| if a > 0.0 { (c / a * 255.0).round() as u8 } else { 0 }).into_iter().chain([(a * 255.0).round() as u8])).collect();
        Pixels { size, rgba }
    }

    fn write(self, layers: &[Layer], canvas: [f32; 2], clear: [f32; 3]) -> Result<Scene> {
        let mut images = Vec::new();
        // The binding of each texture that is used.
        let mut bound: HashMap<usize, usize> = HashMap::new();
        for at in layers.iter().filter_map(texture_of) {
            if let std::collections::hash_map::Entry::Vacant(entry) = bound.entry(at) {
                entry.insert(images.len());
                let (kind, bytes) = match &self.textures[at].content {
                    Content::Pixels(pixels) => ("png", pixels.png()?),
                    Content::Picture(kind, bytes) => (*kind, bytes.clone()),
                    Content::Video(_) => bail!("a film can't be a layer"),
                };
                images.push((format!("layer-{}.{kind}", images.len() + 1), bytes));
            }
        }
        // Each mask's picture and first channel, in the order the effects ask for them.
        let first_mask = images.len();
        let mut channels: Vec<Vec<u8>> = Vec::new();
        let mut masks = Vec::new();
        for mask in layers.iter().flat_map(|layer| &layer.effects).filter_map(|effect| effect.mask.as_ref()) {
            if channels.len() % 3 + mask.channels > 3 {
                channels.push(Vec::new());
            }
            masks.push((first_mask + channels.len() / 3, channels.len() % 3));
            channels.extend((0..mask.channels).map(|channel| mask.pixels.channel(channel, MASK)));
        }
        for three in channels.chunks(3) {
            let value = |channel: usize, i: usize| three.get(channel).and_then(|c| c.get(i)).copied().unwrap_or(0);
            let rgba = (0..(MASK * MASK) as usize).flat_map(|i| [value(0, i), value(1, i), value(2, i), 255]).collect();
            images.push((format!("mask-{}.png", images.len() - first_mask + 1), Pixels { size: [MASK; 2], rgba }.png()?));
        }

        let mut code = String::from("// Made by Glaze from a Wallpaper Engine scene.\n");
        let out = &mut code;
        writeln!(out, "const CANVAS = {};", vec2(canvas))?;
        for i in 0..images.len() {
            writeln!(out, "@group(0) @binding({}) var image{i}: texture_2d<f32>;\n@group(0) @binding({}) var sampler{i}: sampler;", i * 2 + 1, i * 2 + 2)?;
        }
        out.push_str(HELPERS);
        if layers.iter().any(|layer| layer.lean != [0.0; 2]) || layers.iter().flat_map(|l| &l.effects).any(|e| e.body.contains("pointer()")) {
            out.push_str("// Where the cursor is on this screen, from its middle.\nfn pointer() -> vec2f {\n    return clamp(paper.mouse / paper.resolution, vec2f(0.0), vec2f(1.0)) - 0.5;\n}\n");
        }
        // What the layers so far add up to at a place in the scene.
        writeln!(out, "fn sum0(p: vec2f) -> vec3f {{\n    return {};\n}}", vec3(clear))?;
        let mut masks = masks.into_iter();
        for (i, layer) in layers.iter().enumerate() {
            self.write_layer(out, i, layer, &bound, &mut masks, canvas)?;
        }
        writeln!(
            out,
            "fn wallpaper(frag: vec2f) -> vec4f {{\n    let q = (frag - 0.5 * paper.resolution) / fit();\n    let p = vec2f(q.x, -q.y) + 0.5 * CANVAS;\n    return vec4f(clamp(sum{}(p), vec3f(0.0), vec3f(1.0)), 1.0);\n}}",
            layers.len()
        )?;
        glaze_theme::stack::check::shader_base(&code, &Default::default()).map_err(|e| anyhow::anyhow!("the shader made from it is wrong: {} (line {:?})", e.message, e.line))?;
        let fps = if code.contains("fn pointer") { 60 } else { 30 };
        Ok(Scene { code, images, film: None, fps, missing: self.missing, used: BTreeSet::new() })
    }

    /// `sum{i+1}`: the layers so far with this one over them, and the functions it draws with.
    fn write_layer(&self, out: &mut String, i: usize, layer: &Layer, bound: &HashMap<usize, usize>, masks: &mut impl Iterator<Item = (usize, usize)>, canvas: [f32; 2]) -> Result<()> {
        // A layer that fills the scene grows by as much as it can lean, so no edge shows.
        let fills = layer.place.angle == 0.0 && (0..2).all(|k| layer.size[k].abs() >= canvas[k] * 0.98);
        let size = [0, 1].map(|k| if fills { layer.size[k] + layer.lean[k].abs() * canvas[k] * layer.size[k].signum() } else { layer.size[k] });
        let mut center = vec2(layer.place.at);
        if layer.lean != [0.0; 2] {
            // The cursor counts down, the scene up.
            write!(center, " - pointer() * {}", vec2([layer.lean[0] * canvas[0], -layer.lean[1] * canvas[1]]))?;
        }
        let (size, angle) = (vec2(size), num(layer.place.angle));
        if let Paint::Particles(particles) = &layer.paint {
            return self.write_particles(out, i, layer, particles, &center, bound);
        }

        // Its picture first, then a function for each effect that calls the one before it.
        write!(out, "fn step{i}_0(uv: vec2f) -> vec4f {{\n    ")?;
        match layer.paint {
            Paint::Texture(at) => out.push_str(&self.sample(at, bound[&at], "uv", &size)?),
            Paint::Below => write!(out, "return vec4f(sum{i}(from_layer(uv, {center}, {size}, {angle})), 1.0);")?,
            _ => out.push_str("return vec4f(1.0);"),
        }
        out.push_str("\n}\n");
        for (n, effect) in layer.effects.iter().enumerate() {
            let mut body = effect.body.replace("PREV", &format!("step{i}_{n}"));
            if effect.mask.is_some() {
                let (image, channel) = masks.next().context("a mask is missing")?;
                let look = |swizzle: &str| format!("textureSampleLevel(image{image}, sampler{image}, uv, 0.0).{swizzle}");
                body = body.replace("MASK", &look(["r", "g", "b"][channel])).replace("FLOW", &look(["rg", "gb", "gb"][channel]));
            }
            writeln!(out, "fn step{i}_{}(uv: vec2f) -> vec4f {{\n    {body}\n}}", n + 1)?;
        }

        let last = layer.effects.len();
        let below = matches!(layer.paint, Paint::Below);
        let alpha = if layer.blend == COVERS && layer.effects.iter().all(|e| e.opaque) { "1.0" } else { "c.a" };
        let whole = below && layer.alpha == 1.0 && layer.blend <= 0 && layer.effects.iter().all(|e| e.opaque);
        writeln!(
            out,
            "fn sum{}(p: vec2f) -> vec3f {{\n    let uv = onto(p, {center}, {size}, {angle});\n    let there = cover(uv, {size});\n    if there <= 0.0 {{\n        return sum{i}(p);\n    }}\n    let c = step{i}_{last}(uv);\n    let color = c.rgb * {};",
            i + 1,
            vec3(layer.color)
        )?;
        if whole {
            out.push_str("    return color;\n}\n");
        } else {
            writeln!(out, "    let under = sum{i}(p);\n    return {};\n}}", over(layer.blend, &format!("{alpha} * there * {}", num(layer.alpha))))?;
        }
        Ok(())
    }

    /// Reads texture `at` at `uv` of its picture (one frame of it, when it moves).
    fn sample(&self, at: usize, image: usize, uv: &str, size: &str) -> Result<String> {
        let texture = &self.textures[at];
        let look = |uv: &str, used: &str| format!("textureSampleLevel(image{image}, sampler{image}, {uv}, level(vec2f(textureDimensions(image{image})) * {used}, {size}))");
        if texture.frames.is_empty() {
            let used = vec2(texture.used);
            // Beyond its edge a picture goes on mirrored, so what an effect pulls in from there fits.
            return Ok(format!("return {};", look(&format!("(1.0 - abs(1.0 - abs({uv}))) * {used}"), &used)));
        }
        let frames = &texture.frames[..texture.frames.len().min(MOST_FRAMES)];
        let seconds: f32 = frames.iter().map(|frame| frame.seconds).sum();
        let all = frames.iter().map(|f| format!("vec4f({}, {}, {}, {})", num(f.rect[0]), num(f.rect[1]), num(f.rect[2]), num(f.rect[3]))).collect::<Vec<_>>().join(", ");
        Ok(format!(
            "var frames = array<vec4f, {n}>({all});\n    let frame = frames[u32(fract(paper.time / {}) * {n}.0) % {n}u];\n    return {};",
            num(seconds.max(0.01)),
            look(&format!("frame.xy + clamp({uv}, vec2f(0.005), vec2f(0.995)) * frame.zw"), "frame.zw"),
            n = frames.len(),
        ))
    }

    /// Each of a few sheets of cells moves along at its own pace; a cell holds one sprite, which
    /// fades in and out and then stands somewhere else in it.
    fn write_particles(&self, out: &mut String, i: usize, layer: &Layer, particles: &Particles, center: &str, bound: &HashMap<usize, usize>) -> Result<()> {
        let [long, wide] = layer.size;
        let area = particles.region.map(|half| half * 2.0 + long).iter().product::<f32>();
        // Sprites stay in their cell, so there are enough sheets that they fit.
        let roomy = |sheets: f32| area * sheets / particles.count;
        let sheets = (2..=6).find(|&n| roomy(n as f32) >= long * wide * 1.3).unwrap_or(6);
        let cell = roomy(sheets as f32).max(long * wide * 1.3);
        let cell = [(cell * long / wide).sqrt(), (cell * wide / long).sqrt()];
        let fast = particles.speed[0].hypot(particles.speed[1]);
        let way = if fast > 0.0 { particles.speed[1].atan2(particles.speed[0]) } else { 0.0 };
        write!(out, "fn sprite{i}(uv: vec2f) -> vec4f {{\n    ")?;
        match particles.texture {
            Some(at) => out.push_str(&self.sample(at, bound[&at], "uv", &vec2(layer.size))?),
            None => out.push_str("let r = length(uv - 0.5) * 2.0;\n    return vec4f(1.0, 1.0, 1.0, pow(max(1.0 - r, 0.0), 2.0));"),
        }
        writeln!(
            out,
            r"
}}
fn sum{next}(p: vec2f) -> vec3f {{
    var under = sum{i}(p);
    let apart = p - ({center});
    if any(abs(apart) > {edge}) {{
        return under;
    }}
    let q = turned(apart, -{way});
    for (var n = 0; n < {sheets}; n++) {{
        let sheet = f32(n);
        let gone = vec2f({fast} * (0.7 + 0.6 * (sheet + 0.5) / {sheets}.0) * paper.time, 0.0);
        let place = (q - gone) / {cell} + sheet * vec2f(0.37, 0.61);
        let id = floor(place);
        let own = dice(id + sheet * 17.0);
        let clock = paper.time / {life} + own.w;
        let turn = floor(clock);
        let age = clock - turn;
        let now = dice(id + vec2f(turn * 7.0, sheet * 31.0 + turn));
        let grown = mix({smallest}, 1.0, now.z);
        let room = max(vec2f(1.0) - {size} / {cell}, vec2f(0.0));
        let at = 0.5 + (now.xy - 0.5) * room{drift};
        // Only those that started where the system sends them out.
        let home = turned((id + at - sheet * vec2f(0.37, 0.61)) * {cell} + gone, {way});
        if any(abs(home) > {region}) {{
            continue;
        }}
        var v = (place - id - at) * {cell} / ({size} * grown);{turning}
        if all(abs(v) < vec2f(0.5)) {{
            let c = sprite{i}(vec2f(v.x, -v.y) + 0.5);
            let shown = c.a * {alpha} * min(min(age / {fade_in}, (1.0 - age) / {fade_out}), 1.0);
            let color = c.rgb * mix({dark}, {light}, now.w) * {tint};
            under = {over};
        }}
    }}
    return under;
}}",
            next = i + 1,
            edge = vec2(particles.region.map(|half| half + long)),
            region = vec2(particles.region),
            way = num(way),
            fast = num(fast),
            cell = vec2(cell),
            size = vec2(layer.size),
            life = num(particles.life),
            smallest = num(particles.smallest),
            drift = if particles.drifts { " * 0.7 + sin(paper.time * vec2f(0.5, 0.7) + own.xy * 6.28) * 0.15 * room" } else { "" },
            turning = if particles.turns { "\n        v = turned(v, now.x * 6.28 + (own.z - 0.5) * paper.time);" } else { "" },
            alpha = num(layer.alpha),
            fade_in = num(particles.fade[0]),
            fade_out = num(particles.fade[1]),
            dark = vec3(particles.colors[0]),
            light = vec3(particles.colors[1]),
            tint = vec3(layer.color),
            over = over(layer.blend, "shown"),
        )?;
        Ok(())
    }
}

fn texture_of(layer: &Layer) -> Option<usize> {
    match &layer.paint {
        Paint::Texture(at) => Some(*at),
        Paint::Particles(particles) => particles.texture,
        _ => None,
    }
}

/// How many pictures `layers` need, the masks among them.
fn images(layers: &[Layer]) -> usize {
    let textures: BTreeSet<usize> = layers.iter().filter_map(texture_of).collect();
    let channels = layers.iter().flat_map(|layer| &layer.effects).filter_map(|effect| effect.mask.as_ref()).fold(0, |sum, mask| {
        let wasted = usize::from(sum % 3 + mask.channels > 3);
        sum + wasted + mask.channels
    });
    textures.len() + channels.div_ceil(3)
}

/// `color` over `under`, as much as `alpha` says.
fn over(blend: i64, alpha: &str) -> String {
    match blend {
        ADDS | 31 => format!("under + color * ({alpha})"),
        COVERS | 0 => format!("mix(under, color, {alpha})"),
        mode => format!("mix(under, blend({mode}, under, color), {alpha})"),
    }
}

/// A number as WGSL writes it.
pub fn num(n: f32) -> String {
    let n = if n.is_finite() { n } else { 0.0 };
    if n < 0.0 { format!("({n:?})") } else { format!("{n:?}") }
}
pub fn vec2(v: [f32; 2]) -> String {
    format!("vec2f({}, {})", num(v[0]), num(v[1]))
}
pub fn vec3(v: [f32; 3]) -> String {
    format!("vec3f({}, {}, {})", num(v[0]), num(v[1]), num(v[2]))
}
