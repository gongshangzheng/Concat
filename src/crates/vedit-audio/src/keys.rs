// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Keys as the edit a person would make: one `batch`, one undo step.

use concat_doc::Tick;
use concat_doc::commands::{Command, KeyProperty};
use concat_doc::model::{Ease, ItemId};
use concat_doc::time::TICKS_PER_SECOND;
use serde_json::{Value, json};
use std::collections::BTreeMap;

use crate::ducking::DuckKey;

/// The batch that clears what volume automation a clip had and writes
/// `keys` in its place.
pub fn commands(item: ItemId, keys: &[DuckKey]) -> Vec<Command> {
    let mut batch = vec![Command::ClearClipKeys {
        item,
        property: KeyProperty::Volume,
    }];
    for (tick, gain) in ticks(keys) {
        batch.push(Command::SetClipKey {
            item,
            property: KeyProperty::Volume,
            at: Tick::new(tick),
            value: gain,
            ease: Ease::LINEAR,
        });
    }
    vec![Command::Batch { commands: batch }]
}

/// The same batch in the API's JSON, for `edit.apply`.
///
/// The API's `setClipKey.at` is a share of the clip, `0..=1`, unlike the
/// document command's tick. Keys are seconds, so the clip's length is
/// needed here.
pub fn batch_json(clip_id: &str, keys: &[DuckKey], length: f64) -> Value {
    let mut batch = vec![json!({
        "op": "clearClipKeys",
        "clipId": clip_id,
        "property": "volume",
    })];
    for (share, gain) in shares(keys, length) {
        batch.push(json!({
            "op": "setClipKey",
            "clipId": clip_id,
            "property": "volume",
            "at": share,
            "value": gain,
            "ease": [0.0, 0.0, 1.0, 1.0],
        }));
    }
    json!({"op": "batch", "commands": batch})
}

/// A whole JSON-RPC call a line transport can be handed as it is.
pub fn request_json(project: &str, clip_id: &str, keys: &[DuckKey], length: f64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "edit.apply",
        "params": {
            "path": project,
            "command": batch_json(clip_id, keys, length),
        },
    })
}

fn ticks(keys: &[DuckKey]) -> Vec<(i64, f64)> {
    let mut out: Vec<(i64, f64)> = Vec::with_capacity(keys.len());
    for key in keys {
        let tick = (key.at.max(0.0) * TICKS_PER_SECOND as f64).round() as i64;
        match out.last_mut() {
            Some((last, gain)) if *last == tick => *gain = key.gain,
            _ => out.push((tick, key.gain)),
        }
    }
    out
}

/// The wire's `at` is a share, and its clock is too coarse to keep two
/// keys closer than a nanoshare apart. The last at one place wins.
fn shares(keys: &[DuckKey], length: f64) -> Vec<(f64, f64)> {
    let mut by_place: BTreeMap<i64, f64> = BTreeMap::new();
    for key in keys {
        let share = (key.at / length.max(1e-9)).clamp(0.0, 1.0);
        let place = (share * 1_000_000_000.0).round() as i64;
        by_place.insert(place, round(key.gain, 9));
    }
    by_place
        .into_iter()
        .map(|(place, gain)| (round(place as f64 / 1_000_000_000.0, 9), gain))
        .collect()
}

fn round(value: f64, places: i32) -> f64 {
    let factor = 10.0_f64.powi(places);
    (value * factor).round() / factor
}

#[cfg(test)]
mod tests {
    use super::*;
    use concat_doc::{RawId, TypedId, Writer};

    fn item() -> ItemId {
        ItemId::from_raw(RawId::from_parts(Writer(0), 1).unwrap())
    }

    #[test]
    fn one_batch_clears_then_writes() {
        let keys = [
            DuckKey { at: 0.0, gain: 1.0 },
            DuckKey { at: 0.5, gain: 0.2 },
            DuckKey { at: 1.0, gain: 1.0 },
        ];
        let list = commands(item(), &keys);
        let [Command::Batch { commands }] = list.as_slice() else {
            panic!("one batch");
        };
        assert!(matches!(
            commands.first(),
            Some(Command::ClearClipKeys {
                property: KeyProperty::Volume,
                ..
            })
        ));
        assert_eq!(commands.len(), 4);
    }

    #[test]
    fn json_names_the_clip_and_its_volume() {
        let keys = [DuckKey {
            at: 0.25,
            gain: 0.5,
        }];
        let value = batch_json("i1", &keys, 1.0);
        assert_eq!(value["op"], "batch");
        assert_eq!(value["commands"][0]["op"], "clearClipKeys");
        assert_eq!(value["commands"][1]["clipId"], "i1");
        assert_eq!(value["commands"][1]["property"], "volume");
        assert_eq!(value["commands"][1]["value"], 0.5);
        assert_eq!(value["commands"][1]["ease"], json!([0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn ticks_at_one_place_collapse_to_the_last() {
        let keys = [
            DuckKey { at: 1.0, gain: 0.9 },
            DuckKey {
                at: 1.000_000_000_1,
                gain: 0.8,
            },
        ];
        let value = batch_json("i1", &keys, 1.0);
        assert_eq!(value["commands"].as_array().unwrap().len(), 2);
        assert_eq!(value["commands"][1]["value"], 0.8);
    }
}
