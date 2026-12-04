//! The inventory's "Save as BVH" on an animation: the agent's own animation
//! written to a `.bvh` file, for Blender and other motion tools. Only the
//! animations `world::inventory::actions::animation_bvh_export_allowed`
//! lets out (the agent created them and holds every right); the rule is
//! asked again when the asset arrives, in case the item changed meanwhile.
//!
//! The asset comes through the avatar animations' own loader (cache, then
//! download), the encoding and the file dialog run off the frame thread,
//! and the result is a line in chat.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How long a save waits for its animation to load before it gives up.
pub const WAIT: Duration = Duration::from_secs(60);

/// Frames per second of the written file. A native animation keeps its
/// keys in time, not in frames; 30 is the editor's rate and the usual one
/// for Second Life BVH files.
pub const FPS: u32 = 30;

/// A save waiting for its animation to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub item: Uuid,
    pub asset: Uuid,
    /// The item's name, the file's suggested name.
    pub name: String,
    pub since: Instant,
}

/// What a save ended with, for its line in chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Saved(PathBuf),
    Cancelled,
    Failed(String),
}

#[derive(Default)]
pub struct Exports {
    pub pending: Vec<Pending>,
    results: Option<(crossbeam_channel::Sender<Outcome>, crossbeam_channel::Receiver<Outcome>)>,
}

impl Exports {
    /// Queue a save; one already waiting for the same item is not doubled.
    pub fn queue(&mut self, item: Uuid, asset: Uuid, name: String, now: Instant) {
        if !self.pending.iter().any(|p| p.item == item) {
            self.pending.push(Pending {
                item,
                asset,
                name,
                since: now,
            });
        }
    }

    /// Where a save's job sends its outcome.
    pub fn sender(&mut self) -> crossbeam_channel::Sender<Outcome> {
        self.results.get_or_insert_with(crossbeam_channel::unbounded).0.clone()
    }

    /// The outcomes of the saves finished since the last call.
    pub fn finished(&mut self) -> Vec<Outcome> {
        self.results.as_ref().map_or_else(Vec::new, |(_, rx)| rx.try_iter().collect())
    }
}

/// The suggested file name: the item's name made safe for a file, as the
/// animation editor names its own exports.
pub fn file_name(item_name: &str) -> String {
    format!("{}.bvh", crate::ik_edit::animation_file_basename(item_name))
}

/// The `.bvh` text of an animation, on the avatar's rest skeleton.
pub fn encode(animation: &aurora_assets::Animation, skeleton: &aurora_assets::Skeleton) -> Result<String, String> {
    aurora_assets::import_animation::encode_bvh(animation, skeleton, FPS).map_err(|e| e.to_string())
}

/// Encode, ask where to save, write: run on a job thread, the dialog
/// included, as the animation editor's own export does.
pub fn save(
    animation: Arc<crate::scene::anim::BoundAnim>,
    skeleton: aurora_assets::Skeleton,
    name: String,
    tx: crossbeam_channel::Sender<Outcome>,
    ctx: egui::Context,
) -> impl FnOnce() + Send + 'static {
    move || {
        let outcome = (|| {
            let text = encode(&animation.anim, &skeleton).map_err(Outcome::Failed)?;
            let Some(path) = rfd::FileDialog::new()
                .add_filter(aurora_i18n::tr!("anim-edit-bvh-filter"), &["bvh"])
                .set_file_name(file_name(&name))
                .save_file()
            else {
                return Err(Outcome::Cancelled);
            };
            crate::ik_edit::write_file_atomic(&path, text.as_bytes()).map_err(Outcome::Failed)?;
            Ok(Outcome::Saved(path))
        })()
        .unwrap_or_else(|outcome| outcome);
        let _ = tx.send(outcome);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_is_queued_once_per_item() {
        let mut exports = Exports::default();
        let now = Instant::now();
        let (item, asset) = (Uuid::from_u128(1), Uuid::from_u128(2));
        exports.queue(item, asset, "Wave".into(), now);
        exports.queue(item, asset, "Wave".into(), now);
        exports.queue(Uuid::from_u128(3), asset, "Wave copy".into(), now);
        assert_eq!(exports.pending.len(), 2);
    }

    #[test]
    fn the_outcomes_come_back_once() {
        let mut exports = Exports::default();
        assert!(exports.finished().is_empty());
        let tx = exports.sender();
        tx.send(Outcome::Cancelled).expect("send");
        tx.send(Outcome::Saved(PathBuf::from("wave.bvh"))).expect("send");
        assert_eq!(
            exports.finished(),
            vec![Outcome::Cancelled, Outcome::Saved(PathBuf::from("wave.bvh"))]
        );
        assert!(exports.finished().is_empty());
    }

    #[test]
    fn the_file_is_named_after_the_item() {
        assert_eq!(file_name("Wave"), "Wave.bvh");
        assert_eq!(file_name("sit: floor/2"), "sit_ floor_2.bvh");
        assert_eq!(file_name("   "), "animation.bvh");
    }

    #[test]
    fn an_animation_is_written_on_the_avatars_skeleton() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/character/avatar_skeleton.xml");
        let skeleton = aurora_assets::Skeleton::parse(&std::fs::read(path).expect("avatar skeleton")).expect("skeleton");
        let animation = aurora_assets::Animation {
            base_priority: 3,
            duration: 1.0,
            emote_name: String::new(),
            loop_in: 0.0,
            loop_out: 1.0,
            looping: false,
            ends_after: None,
            ease_in: 0.3,
            ease_out: 0.3,
            hand_pose: 0,
            joints: Vec::new(),
        };
        let text = encode(&animation, &skeleton).expect("encode");
        assert!(text.starts_with("HIERARCHY"), "{text}");
        assert!(text.contains("ROOT mPelvis"), "{text}");
        assert!(text.contains("MOTION"), "{text}");
    }
}
