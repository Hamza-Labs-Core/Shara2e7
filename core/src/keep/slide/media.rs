// SPDX-License-Identifier: MPL-2.0
//! Write the media after shape renumbering and animation edits. This also
//! covers pasted pictures, group members, and slides with an existing timeline.
use super::*;
use crate::edit::media::{Clip, Play};
use std::fmt::Write;

const MEDIA: &str = "{DAA4B4D4-6D71-4841-9C94-3DE7FCFB9230}";
const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
const TRACK: &str = "{5D01C4A6-D52F-4B54-B2E6-98DE530ACD29}";

impl Writer<'_, '_> {
    fn media_rel(&mut self, kind: &str, part: String) -> String {
        let id = self.relate(kind, part);
        if let Some(rel) = self.rels.iter_mut().find(|r| r.id == id) {
            rel.kind = format!("http://schemas.microsoft.com/office/2007/relationships/{kind}");
        }
        id
    }

    fn embed(&mut self, pic: N, clip: &Clip, patch: &mut Patch) {
        let part = self.package.picture(&clip.bytes, clip.extension, clip.mime);
        let kind = if clip.audio() { "audio" } else { "video" };
        let legacy = self.relate(kind, part.clone());
        let id = self.media_rel("media", part);
        let nv = pic.child("nvPicPr");
        let name = nv.child("cNvPr");
        if !name.child("hlinkClick").is_element() {
            patch.insert(
                name,
                &["hlinkHover", "extLst"],
                r#"<a:hlinkClick r:id="" action="ppaction://media"/>"#,
            );
        }
        let props = nv.child("nvPr");
        for old in props.children().filter(|n| {
            matches!(
                n.tag(),
                "audioFile" | "wavAudioFile" | "videoFile" | "quickTimeFile"
            )
        }) {
            patch.remove(old);
        }
        patch.insert(
            props,
            &["custDataLst", "extLst"],
            &format!(r#"<a:{kind}File r:link="{legacy}"/>"#),
        );
        let p = &clip.play;
        let mut data = format!(
            r#"<p14:trim st="{}" end="{}"/><p14:fade in="{}" out="{}"/>"#,
            p.start, p.tail, p.fade_in, p.fade_out
        );
        if !p.bookmarks.is_empty() {
            data.push_str("<p14:bmkLst>");
            for (time, label) in &p.bookmarks {
                let _ = write!(data, r#"<p14:bmk name="{}" time="{time}"/>"#, escape(label));
            }
            data.push_str("</p14:bmkLst>");
        }
        let list = props.child("extLst");
        let old = list.find("media");
        let mut extra = String::new();
        if old.is_element() {
            // Keep vendor extensions inside a media node we didn't create.
            for tag in ["trim", "fade", "bmkLst"] {
                let child = old.child(tag);
                if child.is_element() {
                    patch.remove(child);
                }
            }
            patch.insert(old, &["extLst"], &data);
            if old.lookup_namespace_uri(Some("p14")).is_none() {
                patch.declare(old, Some("p14"), P14);
            }
            if let Some(attr) = old.attributes().find(|a| a.name() == "embed") {
                patch.replace(attr.range_value(), id);
            } else {
                patch.attr(old, "r:embed", Some(&id));
            }
        } else {
            let _ = write!(
                extra,
                r#"<p:ext uri="{MEDIA}"><p14:media xmlns:p14="{P14}" r:embed="{id}">{data}</p14:media></p:ext>"#
            );
        }
        for track in list.children().filter(|c| c.a("uri") == TRACK) {
            patch.remove(track);
        }
        if let Some(track) = &clip.captions {
            let part = self.package.picture(&track.vtt, "vtt", "text/vtt");
            let id = self.media_rel("media", part);
            let _ = write!(
                extra,
                r#"<p:ext uri="{TRACK}"><shr:track xmlns:shr="urn:shara2e7:captions:1" r:embed="{id}"/></p:ext>"#
            );
        }
        if !extra.is_empty() {
            if list.is_element() {
                patch.append(list, &extra);
            } else {
                patch.append(props, &format!("<p:extLst>{extra}</p:extLst>"));
            }
        }
    }

    pub(super) fn playback(&mut self, xml: String) -> Result<String> {
        let mut changed = HashMap::new();
        for el in &self.slide.elements {
            let Some(clip) = &el.clip else { continue };
            let origin = el.origin.get();
            let copied = self.numbers.get(&el.id);
            let edit = copied.is_some() || origin.is_none_or(|o| o.clip != el.clip);
            if !edit && !self.slide.motion.changed_effects {
                continue;
            }
            let id = copied
                .or_else(|| origin.map(|o| &o.number))
                .context("missing clip id")?;
            changed.insert(id.clone(), (clip.clone(), edit));
        }
        if changed.is_empty() {
            return Ok(xml);
        }
        let doc = parse_text(&xml)?;
        let root = doc.root_element();
        let mut patch = Patch::new(&xml);
        for (prefix, ns) in [("a", NS_A), ("r", NS_R), ("p", NS_P)] {
            if root.lookup_namespace_uri(Some(prefix)).is_none() {
                patch.declare(root, Some(prefix), ns);
            }
        }
        let timing = root.child("timing");
        let tree = timing.find("cTn").child("childTnLst");
        let main = timing.descendants().find(|v| v.a("nodeType") == "mainSeq");
        let mut next = timing
            .descendants()
            .filter(|n| n.tag() == "cTn")
            .filter_map(|n| n.a("id").parse::<u32>().ok())
            .max()
            .unwrap_or(2)
            .max(2);
        ensure!(next < u32::MAX - 65536, "timing ids exhausted");
        let mut calls = String::new();
        let mut nodes = String::new();
        for pic in root.descendants().filter(|n| n.tag() == "pic") {
            let id = pic.child("nvPicPr").child("cNvPr").a("id");
            let Some((clip, edit)) = changed.get(id) else {
                continue;
            };
            ensure!(id.parse::<u32>().is_ok(), "media shape id");
            if *edit {
                self.embed(pic, clip, &mut patch);
            }
            let play = &clip.play;
            let target = |n: N| n.find("spTgt").a("spid") == id;
            let old = timing
                .descendants()
                .find(|n| n.tag() == "cMediaNode" && target(*n));
            if let Some(old) = old {
                patch.attr(old, "vol", Some(&play.volume.to_string()));
                patch.attr(old, "mute", Some(bit(play.muted)));
                patch.attr(old, "showWhenStopped", Some(bit(!play.hide)));
                patch.attr(old, "numSld", Some(&play.slides.to_string()));
                let tn = old.child("cTn");
                patch.attr(tn, "repeatCount", play.looping.then_some("indefinite"));
            } else {
                next += 1;
                nodes.push_str(&media_node(id, clip, next));
            }
            let mut toggle = false;
            let mut auto = false;
            for cmd in timing
                .descendants()
                .filter(|n| n.tag() == "cmd" && target(*n))
            {
                if cmd.a("cmd") == "togglePause" {
                    toggle = true;
                }
                if cmd.a("cmd").starts_with("play")
                    && let Some(branch) = cmd
                        .ancestors()
                        .find(|n| n.a("presetClass") == "mediacall")
                        .and_then(|n| n.parent())
                {
                    // A volume or trim edit leaves an existing automatic cue and
                    // its neighbours exactly where the author put them.
                    if play.automatic
                        && cmd
                            .ancestors()
                            .any(|n| matches!(n.a("nodeType"), "withEffect" | "afterEffect"))
                    {
                        auto = true;
                    } else {
                        let mut group = branch;
                        for ancestor in branch.ancestors().skip(1) {
                            if matches!(
                                ancestor.a("nodeType"),
                                "mainSeq" | "interactiveSeq" | "tmRoot"
                            ) {
                                break;
                            }
                            if ancestor.tag() == "par" {
                                if ancestor
                                    .descendants()
                                    .filter(|v| v.tag() == "spTgt")
                                    .nth(1)
                                    .is_some()
                                {
                                    break;
                                }
                                group = ancestor;
                            }
                        }
                        patch.remove(group);
                    }
                }
            }
            // A narration starts with its own node, unless a cue plays it.
            let cond = old
                .map(|n| n.child("cTn").child("stCondLst").child("cond"))
                .filter(|n| n.is_element());
            if let Some(cond) = cond {
                let own = play.narrates() && !auto;
                patch.attr(cond, "delay", Some(if own { "0" } else { "indefinite" }));
            }
            if !toggle && !play.narrates() {
                let seq = next + 1;
                next += 1;
                let body = call(id, &mut next, false, "");
                let click = format!(
                    r#"<p:cond evt="onClick" delay="0"><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl></p:cond>"#
                );
                let _ = write!(
                    nodes,
                    r#"<p:seq concurrent="1" nextAc="seek"><p:cTn id="{seq}" restart="whenNotActive" fill="hold" evtFilter="cancelBubble" nodeType="interactiveSeq"><p:stCondLst>{click}</p:stCondLst><p:endSync evt="end" delay="0"><p:rtn val="all"/></p:endSync><p:childTnLst>{body}</p:childTnLst></p:cTn><p:nextCondLst>{click}</p:nextCondLst></p:seq>"#
                );
            }
            if play.automatic && !auto && !play.narrates() {
                let seq = main.map_or("2", |n| n.a("id"));
                calls.push_str(&call(id, &mut next, true, seq));
            }
        }
        if !calls.is_empty() {
            if let Some(seq) = main {
                let list = seq.child("childTnLst");
                if let Some(first) = list.children().find(Node::is_element) {
                    patch.before(first, &calls);
                } else if list.is_element() {
                    patch.append(list, &calls);
                } else {
                    patch.append(seq, &format!("<p:childTnLst>{calls}</p:childTnLst>"));
                }
            } else {
                let seq = if timing.is_element() { next + 1 } else { 2 };
                let calls = calls.replace(r#"<p:tn val="2"/>"#, &format!(r#"<p:tn val="{seq}"/>"#));
                nodes.insert_str(0,&format!(r#"<p:seq concurrent="1" nextAc="seek"><p:cTn id="{seq}" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{calls}</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq>"#));
            }
        }
        if !nodes.is_empty() {
            if tree.is_element() {
                patch.append(tree, &nodes);
            } else if timing.find("cTn").is_element() {
                patch.append(
                    timing.find("cTn"),
                    &format!("<p:childTnLst>{nodes}</p:childTnLst>"),
                );
            } else {
                let body = format!(
                    r#"<p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst>{nodes}</p:childTnLst></p:cTn></p:par></p:tnLst>"#
                );
                if timing.is_element() {
                    patch.insert(timing, &["bldLst", "extLst"], &body);
                } else {
                    patch.insert(root, &["extLst"], &format!("<p:timing>{body}</p:timing>"));
                }
            }
        }
        Ok(patch.finish(0..xml.len()))
    }
}

fn bit(b: bool) -> &'static str {
    if b { "1" } else { "0" }
}

fn media_node(id: &str, clip: &Clip, number: u32) -> String {
    let tag = if clip.audio() { "audio" } else { "video" };
    let Play {
        volume,
        muted,
        hide,
        slides,
        looping,
        narration,
        ..
    } = clip.play;
    let repeat = if looping {
        r#" repeatCount="indefinite""#
    } else {
        ""
    };
    let voice = if narration && clip.audio() {
        r#" isNarration="1""#
    } else {
        ""
    };
    let start = if clip.play.narrates() {
        "0"
    } else {
        "indefinite"
    };
    format!(
        r#"<p:{tag}{voice}><p:cMediaNode vol="{volume}" mute="{}" numSld="{slides}" showWhenStopped="{}"><p:cTn id="{number}"{repeat} fill="hold" display="0"><p:stCondLst><p:cond delay="{start}"/></p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl></p:cMediaNode></p:{tag}>"#,
        bit(muted),
        bit(!hide)
    )
}

fn call(id: &str, next: &mut u32, auto: bool, seq: &str) -> String {
    let (command, effect, preset, start) = if auto {
        (
            "playFrom(0.0)",
            "withEffect",
            1,
            format!(
                r#"<p:cond delay="indefinite"/><p:cond evt="onBegin" delay="0"><p:tn val="{}"/></p:cond>"#,
                escape(seq)
            ),
        )
    } else {
        (
            "togglePause",
            "clickEffect",
            2,
            r#"<p:cond delay="0"/>"#.to_owned(),
        )
    };
    let [a, b, c, d] = std::array::from_fn(|_| {
        *next += 1;
        *next
    });
    format!(
        r#"<p:par><p:cTn id="{a}" fill="hold"><p:stCondLst>{start}</p:stCondLst><p:childTnLst><p:par><p:cTn id="{b}" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="{c}" presetID="{preset}" presetClass="mediacall" presetSubtype="0" fill="hold" nodeType="{effect}"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:cmd type="call" cmd="{command}"><p:cBhvr><p:cTn id="{d}" dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl></p:cBhvr></p:cmd></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>"#
    )
}
