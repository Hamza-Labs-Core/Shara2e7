// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::edit::media::{Clip, Play};

/// A legacy link may be external (even "NULL") alongside a real p14 embed.
/// Never resolve it through the filesystem, a browser or a player.
pub(super) fn read(n: N, rels: &Relations, parts: &Parts, media: &mut Media) -> Option<Arc<Clip>> {
    if n.tag() != "pic" {
        return None;
    }
    let nv = n.child("nvPicPr").child("nvPr");
    let movie = nv.find("media");
    let local = |id: &str| {
        rels.ids
            .get(id)
            .filter(|_| !id.is_empty() && !rels.external.contains(id))
    };
    let path = [
        movie.a("embed"),
        nv.child("videoFile").a("link"),
        nv.child("audioFile").a("link"),
        nv.child("wavAudioFile").a("embed"),
    ]
    .into_iter()
    .find_map(local)?;
    let mut clip = Clip::new(path.rsplit_once('.')?.1, media.payload(parts, path).ok()?).ok()?;
    clip.play = play(n);
    clip.captions = nv
        .descendants()
        .filter(|v| matches!(v.tag(), "track" | "captionTrack" | "caption" | "captions"))
        .flat_map(|v| [v.a("embed"), v.a("id"), v.a("link")])
        .filter_map(local)
        .find_map(|p| media.track(parts, p));
    Some(Arc::new(clip))
}

/// How PowerPoint plays the media object `n`.
pub(crate) fn play(n: N) -> Play {
    let movie = n.child("nvPicPr").child("nvPr").find("media");
    let id = n.find("cNvPr").a("id");
    let timing = n.document().root_element().child("timing");
    let target = |v: N| v.find("spTgt").a("spid") == id;
    let node = timing
        .descendants()
        .find(|v| v.tag() == "cMediaNode" && target(*v))
        .unwrap_or(n.document().root());
    let tn = node.child("cTn");
    let automatic = tn.child("stCondLst").child("cond").a("delay") == "0"
        || timing.descendants().any(|v| {
            v.tag() == "cmd"
                && v.a("cmd").starts_with("play")
                && target(v)
                && v.ancestors()
                    .any(|a| matches!(a.a("nodeType"), "withEffect" | "afterEffect"))
        });
    let trim = movie.child("trim");
    let fade = movie.child("fade");
    let number = |n: N, key: &str| n.a(key).parse().unwrap_or(0);
    Play {
        start: number(trim, "st"),
        tail: number(trim, "end"),
        fade_in: number(fade, "in"),
        fade_out: number(fade, "out"),
        volume: node.a("vol").parse::<u32>().unwrap_or(80000).min(100000),
        muted: node.yes("mute"),
        automatic,
        looping: tn.a("repeatCount") == "indefinite",
        slides: number(node, "numSld").max(1),
        narration: node.parent().is_some_and(|v| v.yes("isNarration")),
        hide: matches!(node.a("showWhenStopped"), "0" | "false"),
        bookmarks: movie
            .child("bmkLst")
            .children()
            .filter(|b| b.tag() == "bmk" && b.a("name").len() <= 256)
            .take(256)
            .map(|b| (number(b, "time"), b.a("name").to_owned()))
            .collect(),
    }
}
