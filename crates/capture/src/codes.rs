use glaze_app::glaze_ui::Image;

/// Overlap the strips so a long capture never needs another full-size frame to decode it.
pub fn read(image: &Image) -> Vec<String> {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut decoder = quircs::Quirc::default();
    let mut gray = Vec::new();
    let mut codes = Vec::new();
    let mut top = 0;
    loop {
        let end = h.min(top + 2560);
        gray.clear();
        gray.extend(image.pixels[top * w * 4..end * w * 4].as_chunks::<4>().0.iter().map(|&[b, g, r, _]| {
            ((u16::from(r) * 77 + u16::from(g) * 150 + u16::from(b) * 29) >> 8) as u8
        }));
        for grid in decoder.identify(w, end - top, &gray).flatten() {
            if let Ok(data) = grid.decode()
                && let Ok(value) = String::from_utf8(data.payload)
                && !value.is_empty() && !value.contains('\0') && !codes.contains(&value)
            {
                codes.push(value);
            }
        }
        if end == h {
            return codes;
        }
        top = end - 512;
    }
}

pub fn link(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, address)| {
        (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            && !address.starts_with(['/', '?', '#'])
            && !address.is_empty()
            && address.bytes().all(|c| c.is_ascii_graphic() && !matches!(c, b'\\' | b'"'))
    })
}

pub fn wifi(value: &str) -> Option<(String, String)> {
    let mut chars = value.strip_prefix("WIFI:")?.chars();
    let (mut name, mut password) = (String::new(), String::new());
    let mut field = String::new();
    while let Some(c) = chars.next() {
        match c {
            '\\' => field.push(chars.next()?),
            ';' => {
                match field.split_once(':') {
                    Some(("S", s)) => name = s.into(),
                    Some(("P", s)) => password = s.into(),
                    _ => {}
                }
                field.clear();
            }
            _ => field.push(c),
        }
    }
    (!name.is_empty()).then_some((name, password))
}

#[test]
fn only_web_links_can_open_and_wifi_fields_can_contain_punctuation() {
    assert!(link("HTTPS://example.org/x?a=1"));
    for s in ["file:///c:/x", "javascript:alert(1)", "https://x\nhidden", "https://"] {
        assert!(!link(s));
    }
    assert_eq!(wifi(r"WIFI:T:WPA;P:a\;b\\c;S:Café\:1;;"), Some(("Café:1".into(), r"a;b\c".into())));
}
