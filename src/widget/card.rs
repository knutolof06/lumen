//! Kartın içeriği (Adaptive Card). Widget'larda sürükleme yoktur; sürgünün yerini dokunulan
//! on basamaklı bir ışık çubuğu alır.

use serde_json::{Value, json};

use crate::engine::{Screen, Status};
use crate::link::State;
use crate::theme;

use super::draw;

pub const OPEN: &str = "ac";
/// Kartın gerçek ölçüsü 300×304 (küçük: 300×146). İlk 46 pikseli panonun kendi başlığı kaplar.
const W: f32 = 300.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Size {
    Small,
    Medium,
}

/// Çubuk basamağının fiili → istenen parlaklık ("=30").
pub fn level_of(verb: &str) -> Option<f32> {
    verb.strip_prefix('=')?.parse().ok().filter(|v| (0.0..=100.0).contains(v))
}

fn text(s: &str, more: Value) -> Value {
    // Zemin her temada loş bir odadır: yazı hep açık renk.
    let mut v = json!({ "type": "TextBlock", "text": s, "color": "light", "spacing": "none" });
    if let (Some(v), Value::Object(more)) = (v.as_object_mut(), more) {
        v.extend(more);
    }
    v
}

fn steps(level: f32, height: f32) -> Value {
    let columns: Vec<Value> = (1..=10)
        .map(|i| {
            let v = i as f32 * 10.0;
            // En alttaki basamaklar da yandığı belli olacak kadar parlak başlar.
            let (color, alpha) =
                if level >= v - 5.0 { (theme::light(24.0 + v * 0.76), 1.0) } else { (theme::TRACK, 0.35) };
            json!({
                "type": "Column", "width": "stretch", "spacing": "none",
                "selectAction": { "type": "Action.Execute", "verb": format!("={v}"), "title": format!("Parlaklık %{v}") },
                "items": [{ "type": "Image", "url": draw::step(26.0, height, color, alpha), "size": "stretch", "altText": format!("%{v}") }]
            })
        })
        .collect();
    json!({ "type": "ColumnSet", "spacing": "medium", "columns": columns })
}

/// Ekranların adı ve değeri, masadaki sırayla.
fn labels(screens: &[Screen]) -> Value {
    let mut sorted: Vec<&Screen> = screens.iter().collect();
    sorted.sort_by_key(|s| s.rect[0]);
    let columns: Vec<Value> = sorted
        .iter()
        .take(4)
        .map(|s| {
            let value = match s.status {
                Status::Ready => format!("{:.0}", s.value),
                Status::Probing => "…".into(),
                Status::Unsupported => "—".into(),
            };
            json!({
                "type": "Column", "width": "stretch", "spacing": "none",
                "items": [
                    text(&value, json!({ "weight": "bolder", "horizontalAlignment": "center" })),
                    text(s.short_name(), json!({ "size": "small", "horizontalAlignment": "center", "isSubtle": true })),
                ]
            })
        })
        .collect();
    json!({ "type": "ColumnSet", "spacing": "none", "columns": columns })
}

/// `None`: Lumen çalışmıyor.
pub fn card(state: Option<&State>, size: Size) -> String {
    let h = if size == Size::Small { 146.0 } else { 304.0 };
    let (back, body) = match state {
        None => (
            draw::room(W, h, 0.0, &[], None),
            vec![
                text("Lumen kapalı", json!({ "size": "large", "weight": "bolder" })),
                text("Açınca parlaklığı buradan ayarlayabilirsin.", json!({ "size": "small", "wrap": true, "isSubtle": true })),
                json!({ "type": "ActionSet", "spacing": "medium", "actions": [
                    { "type": "Action.Execute", "verb": OPEN, "title": "Lumen'i aç" }
                ] }),
            ],
        ),
        Some(s) => {
            let head = text(&format!("{:.0}", s.level), json!({ "size": "extraLarge", "weight": "bolder" }));
            if size == Size::Small || s.screens.is_empty() {
                (draw::room(W, h, s.level, &[], None), vec![head, steps(s.level, 30.0)])
            } else {
                // Ekranlar arka plan resminde çizilidir; araya onların boyu kadar boşluk girer.
                let gap = json!({ "type": "Container", "minHeight": "96px", "spacing": "none", "items": [] });
                (
                    draw::room(W, h, s.level, &s.screens, Some([15.0, 88.0, 285.0, 170.0])),
                    vec![head, gap, labels(&s.screens), steps(s.level, 40.0)],
                )
            }
        }
    };
    json!({
        "type": "AdaptiveCard",
        "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
        "version": "1.5",
        "backgroundImage": { "url": back, "fillMode": "cover" },
        "body": body
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(level: f32) -> State {
        let screen = |i: i32, name: &str| Screen {
            name: name.into(),
            rect: [i * 3840, 0, (i + 1) * 3840, 2160],
            value: level,
            status: Status::Ready,
        };
        State { level, screens: vec![screen(0, "AOC 27G2G3"), screen(1, "ASUS XG27UCDMG"), screen(2, "ASUS VG24V")] }
    }

    #[test]
    fn fiiller() {
        assert_eq!(level_of("=30"), Some(30.0));
        for bad in ["30", "=300", "=-1", "=NaN", "=x", OPEN] {
            assert_eq!(level_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn kart_gecerli() {
        for size in [Size::Small, Size::Medium] {
            for s in [None, Some(state(45.0)), Some(State { level: 5.0, screens: vec![] })] {
                let c = card(s.as_ref(), size);
                let v: Value = serde_json::from_str(&c).unwrap();
                assert!(v["body"].as_array().unwrap().len() >= 2);
                assert!(c.len() < 400_000, "{} bayt", c.len());
            }
        }
        let v: Value = serde_json::from_str(&card(Some(&state(45.0)), Size::Medium)).unwrap();
        let bar = v["body"].as_array().unwrap().last().unwrap()["columns"].as_array().unwrap().clone();
        assert_eq!(bar.len(), 10);
        assert_eq!(level_of(bar[2]["selectAction"]["verb"].as_str().unwrap()), Some(30.0));
    }
}
