// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! SenseVoiceSmall's own output: the tags it puts in front of the words, the
//! words themselves, and the coarse times it gives them.
//!
//! The decoder answers one line per clip: a run of `<|...|>` tags saying what
//! it made of the sound - the language, the emotion, the event, whether
//! numbers were written out - then the transcript. With inverse text
//! normalisation on (`<|withitn|>`, which is what this chain asks for) the
//! transcript carries its punctuation and keeps the colloquial words, which
//! is the whole reason the A/B experiment picked this model: `呃`, `那个` and
//! `就是说` survive it.
//!
//! [`Raw::decode`] is what separates the two. The words are left exactly as
//! the model wrote them - no case folding, no punctuation cleanup, no filler
//! removal - because a reviewer cutting on a transcript has to see what was
//! said.
//!
//! The times are the model's own, and they are coarse: the CTC spike per
//! token, reported as a span a few frames wide. On the 20 second sample in
//! `experiments/model-ab` they are 174 ms out at the mean and 2.0 s out at
//! worst, which is why [`crate::transcript::Transcript::fuse`] takes them as
//! the fallback and the aligner's as the times to cut on.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Fail;

/// How the speaker sounded, when the model commits to an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Emotion {
    /// No strong feeling either way.
    Neutral,
    /// Laughing or cheerful.
    Happy,
    /// Downcast.
    Sad,
    /// Angry.
    Angry,
    /// Afraid.
    Fearful,
    /// Revolted.
    Disgusted,
    /// Taken aback.
    Surprised,
    /// Something else the eight cover.
    Other,
    /// The model declines to say.
    Unknown,
}

/// What the model heard besides speech.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// Speech, the ordinary case.
    Speech,
    /// Music under or instead of speech.
    Bgm,
    /// Laughter.
    Laughter,
    /// Applause.
    Applause,
    /// Crying.
    Cry,
    /// A sneeze.
    Sneeze,
    /// A breath - the one the pause analysis wants to know about.
    Breath,
    /// A cough.
    Cough,
    /// Singing.
    Sing,
    /// Speech over noise.
    SpeechNoise,
    /// Nothing said at all.
    NoSpeech,
}

/// Whether the numbers in the transcript were written out (`一百` rather than
/// `100`). This chain always asks for them to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Itn {
    /// Inverse text normalisation was on.
    With,
    /// It was off, and the transcript is the model's raw reading.
    Without,
}

/// One token of the transcript, with the span the model gave it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Token {
    /// The token's text: usually one character, sometimes a whole word.
    pub text: String,
    /// Milliseconds from the start of the clip.
    pub start_ms: u32,
    /// Milliseconds from the start of the clip.
    pub end_ms: u32,
}

/// The decoder's answer for one clip, as it comes back from funasr: the
/// tagged line, and the per-token times beside it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Raw {
    /// The tagged transcript, the tags included.
    pub text: String,
    /// One entry per token, in the same order as `timestamp`.
    pub words: Vec<String>,
    /// One `[start, end]` per token, in milliseconds.
    pub timestamp: Vec<[u32; 2]>,
}

/// The same answer with the tags read instead of carried.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heard {
    /// The language tag, when the model gave one: `zh`, `yue`, `zh/en`.
    pub language: Option<String>,
    /// The emotion tag.
    pub emotion: Option<Emotion>,
    /// The event tag.
    pub event: Option<Event>,
    /// The normalisation tag.
    pub itn: Option<Itn>,
    /// What was said, punctuation and colloquial words included.
    pub text: String,
    /// The tokens with their coarse times.
    pub tokens: Vec<Token>,
}

impl Heard {
    /// The characters of [`Self::text`] that are words rather than
    /// punctuation, in order - the sequence an aligner lines its times up
    /// with.
    pub fn spoken(&self) -> impl Iterator<Item = char> + '_ {
        self.text.chars().filter(|ch| is_spoken(*ch))
    }
}

impl Raw {
    /// Read the tags off the front and put the tokens beside their times.
    ///
    /// Nothing is repaired: a tag the vocabulary does not have, or a token
    /// count that does not match the time count, is a failure rather than a
    /// guess, because either would put the wrong text under the wrong time.
    pub fn decode(&self) -> Result<Heard, Fail> {
        if self.words.len() != self.timestamp.len() {
            return Err(Fail::TokensAndSpans {
                tokens: self.words.len(),
                spans: self.timestamp.len(),
            });
        }

        let mut rest = self.text.trim_start();
        let mut heard = Heard {
            language: None,
            emotion: None,
            event: None,
            itn: None,
            text: String::new(),
            tokens: Vec::new(),
        };
        while let Some(tag) = take_tag(rest) {
            let (inner, after) = tag;
            heard.read_tag(inner)?;
            rest = after;
        }
        heard.text = rest.trim_start().to_string();
        heard.tokens = self
            .words
            .iter()
            .zip(&self.timestamp)
            .map(|(text, span)| Token {
                text: text.clone(),
                start_ms: span[0],
                end_ms: span[1],
            })
            .collect();
        Ok(heard)
    }
}

impl Heard {
    /// Record one tag, and refuse one the model cannot have produced.
    fn read_tag(&mut self, inner: &str) -> Result<(), Fail> {
        let tag = format!("<|{inner}|>");
        if let Some(itn) = match inner {
            "withitn" => Some(Itn::With),
            "woitn" => Some(Itn::Without),
            _ => None,
        } {
            self.itn = Some(itn);
            return Ok(());
        }
        if let Some(emotion) = Emotion::from_tag(inner) {
            self.emotion = Some(emotion);
            return Ok(());
        }
        if let Some(event) = Event::from_tag(inner) {
            self.event = Some(event);
            return Ok(());
        }
        if LANGUAGES.split(' ').any(|code| code == inner) {
            // The first language tag is the one the clip was read as; a
            // second would be the model hedging, and it does not.
            if self.language.is_none() {
                self.language = Some(inner.to_string());
            }
            return Ok(());
        }
        if TASKS_AND_OTHER.split(' ').any(|name| name == inner) || special(inner) {
            return Ok(());
        }
        Err(Fail::UnknownTag(tag))
    }
}

impl Emotion {
    /// The emotion a tag names, if it names one.
    pub fn from_tag(inner: &str) -> Option<Self> {
        Some(match inner {
            "NEUTRAL" => Self::Neutral,
            "HAPPY" => Self::Happy,
            "SAD" => Self::Sad,
            "ANGRY" => Self::Angry,
            "FEARFUL" => Self::Fearful,
            "DISGUSTED" => Self::Disgusted,
            "SURPRISED" => Self::Surprised,
            "OTHER" => Self::Other,
            "EMO_UNKNOWN" => Self::Unknown,
            _ => return None,
        })
    }
}

impl Event {
    /// The event a tag names, if it names one.
    ///
    /// The closing halves (`<|/Speech|>` and its kin) name the end of an
    /// event and are not events themselves; the model does not use them in a
    /// one-line answer, and reading one as its opening half would claim the
    /// whole clip was that event.
    pub fn from_tag(inner: &str) -> Option<Self> {
        Some(match inner {
            "Speech" => Self::Speech,
            "BGM" => Self::Bgm,
            "Laughter" => Self::Laughter,
            "Applause" => Self::Applause,
            "Cry" => Self::Cry,
            "Sneeze" => Self::Sneeze,
            "Breath" => Self::Breath,
            "Cough" => Self::Cough,
            "Sing" => Self::Sing,
            "Speech_Noise" => Self::SpeechNoise,
            "nospeech" => Self::NoSpeech,
            _ => return None,
        })
    }
}

impl fmt::Display for Emotion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Neutral => "neutral",
            Self::Happy => "happy",
            Self::Sad => "sad",
            Self::Angry => "angry",
            Self::Fearful => "fearful",
            Self::Disgusted => "disgusted",
            Self::Surprised => "surprised",
            Self::Other => "other",
            Self::Unknown => "unknown",
        };
        f.write_str(name)
    }
}

/// Whether `ch` is something that was said rather than punctuation or a
/// space. Chinese characters, Latin letters and digits all count; `，` and
/// `。` do not.
pub fn is_spoken(ch: char) -> bool {
    ch.is_alphanumeric()
}

/// The text between `<|` and `|>` at the start of `text`, and what follows it.
fn take_tag(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("<|")?;
    let end = rest.find("|>")?;
    Some((&rest[..end], &rest[end + 2..]))
}

/// `<|SPECIAL_TOKEN_7|>` and its 34 siblings: padding the vocabulary carries
/// and a decoded line does not.
fn special(inner: &str) -> bool {
    inner
        .strip_prefix("SPECIAL_TOKEN_")
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|n| (1..=35).contains(&n))
}

/// The language codes the model's vocabulary carries, in vocabulary order.
const LANGUAGES: &str = "zh en zh/en en/zh yue minnan wuyu dialect ja de es ru ko fr pt tr \
                         pl ca nl ar sv it id hi fi vi he uk el ms cs ro da hu ta no th ur \
                         hr bg lt la mi ml cy sk te fa lv bn sr az sl kn et mk br eu is hy \
                         ne mn bs kk sq sw gl mr pa si km sn yo so af oc ka be tg sd gu am \
                         yi lo uz fo ht ps tk nn mt sa lb my bo tl mg as tt haw ln ha ba jw \
                         su";

/// The task markers and the tags whose meaning this crate does not need to
/// read further: the closing halves of events, the language-agnostic event
/// marker, and the two unknown markers.
const TASKS_AND_OTHER: &str = "ASR AED SER GBG Event_UNK /Speech /BGM /Laughter /Applause";
