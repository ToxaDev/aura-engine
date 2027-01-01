//! The settings the interface sends, and how they map onto the engine's own
//! `ConvertSettings`.
//!
//! The field set is the converter's, so a chain set up in one sounds the same
//! in the other. Two additions: `mode` (Aura, or Direct — bit-perfect, no DSP
//! at all) and `phase`, which folds the converter's three phase switches
//! (Hybrid-Phase, TFS, continuous alpha) into one choice, plus plain minimum
//! phase, which the converter does not offer but which a player wants for
//! comparison.

use serde::{Deserialize, Serialize};

use crate::audio::converter::dsp::multistage::UpsamplerMode;
use crate::audio::converter::types::{ConvertSettings, LabFeatures, XtcGeometry};
use crate::audio::dsd::{encoder::new_encoder, DsdRate, ModulatorKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Aura,
    Direct,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Linear,
    Minimum,
    Tfs,
    Hybrid,
    Alpha,
}

/// What the player hands the device in Aura mode: PCM at the rack's FS, or
/// the chain's output as one-bit DSD — over DoP, or natively through a DAC's
/// ASIO driver. BIT-PERFECT always plays PCM.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OutputFormat {
    #[default]
    Pcm,
    /// DSD`multiple` (64, 128 or 256; 512 or 1024 natively through an ASIO
    /// driver) of the source's family. The chain runs at the DoP carrier —
    /// ×4, ×8, ×16 — whatever the rack's FS; past DSD256 at ×16, the
    /// modulator interpolating the rest of the way.
    Dsd {
        multiple: u32,
        #[serde(default)]
        modulator: ModulatorKind,
    },
}

/// The DSD multiples DoP carries over a WASAPI stream (DSD256 = 705.6 kHz).
pub const DOP_MULTIPLES: [u32; 3] = [64, 128, 256];
/// The DSD multiples only a DAC's ASIO driver takes, natively (DoP has no
/// carrier for them a DAC plays).
pub const NATIVE_MULTIPLES: [u32; 2] = [512, 1024];
/// The highest FS the DSD output runs the chain at (DSD256's carrier).
pub const DSD_MAX_FS: u32 = 16;

/// The rate the chain runs at for `rate` (the modulator's input): DSD64–
/// DSD256 at their DoP carrier, DSD512 and DSD1024 at ×16 of the base.
pub fn dsd_chain_rate(rate: DsdRate) -> u32 {
    rate.dop_carrier().min(rate.base * DSD_MAX_FS)
}

impl OutputFormat {
    /// The FS the chain runs at for this output: DoP's carrier is a sixteenth
    /// of the DSD rate. None for PCM (the rack's own FS).
    pub fn forced_fs(self) -> Option<u32> {
        match self {
            OutputFormat::Pcm => None,
            OutputFormat::Dsd { multiple, .. } => Some((multiple / 16).min(DSD_MAX_FS)),
        }
    }

    /// Whether the player can play this output format, for the settings
    /// command: a DSD rate DoP carries (or an ASIO driver takes natively:
    /// whether the device does is the stream's to find) and a modulator for
    /// playback (not the converter's only), built for that rate and in this
    /// version — else it would fail only when the stream opens.
    /// The error says why.
    pub fn check(self) -> Result<(), String> {
        let OutputFormat::Dsd { multiple, modulator } = self else { return Ok(()) };
        let offered = DOP_MULTIPLES.contains(&multiple) || NATIVE_MULTIPLES.contains(&multiple);
        let Some(rate) = DsdRate::new(44_100, multiple).filter(|_| offered) else {
            return Err(format!("Output format: DSD{multiple} is not offered (DSD64-DSD256, DSD512 and DSD1024 natively)"));
        };
        let info = modulator.info();
        if !info.realtime {
            return Err(format!("Output format: {} is for the converter only", info.label));
        }
        if !modulator.supports(rate) {
            return Err(if multiple > info.max_multiple {
                format!("Output format: {} is built up to DSD{}", info.label, info.max_multiple)
            } else {
                format!("Output format: {} is built for DSD{} and up", info.label, info.min_multiple)
            });
        }
        if new_encoder(modulator, dsd_chain_rate(rate), rate).is_err() {
            return Err(format!("Output format: {} is not available in this version", info.label));
        }
        Ok(())
    }

    /// DSD512 or DSD1024: only a DAC's ASIO driver plays it (natively).
    pub fn native_only(self) -> bool {
        matches!(self, OutputFormat::Dsd { multiple, .. } if NATIVE_MULTIPLES.contains(&multiple))
    }

    /// The DSD rate a stream sends at `out_rate`, the chain's output rate (a
    /// source at or above the carrier steps FS up, and the DSD rate with it,
    /// as PCM does): None for PCM, or when `out_rate` is no DoP carrier of
    /// DSD64–DSD256 — the caller plays PCM then. DSD512 and DSD1024 (the
    /// chain at ×16) stay at the rate asked for, or step up with a source
    /// above ×16, to DSD1024 at most.
    ///
    /// `keep_48k` off (the default), a 48 kHz family chain sends the 44.1
    /// kHz family's DSD rate of the same multiple: many DACs (a TEAC UD-501)
    /// take DSD at 2.8/5.6/11.2 MHz only and play a 6.144 MHz DoP stream as
    /// PCM - quiet noise. The output takes the chain's rate down by 147/160
    /// before the modulator (`output::family`); the chain is as it was.
    pub fn dsd_at(self, out_rate: u32, keep_48k: bool) -> Option<(DsdRate, ModulatorKind)> {
        let OutputFormat::Dsd { multiple: asked, modulator } = self else { return None };
        let found = [44_100, 48_000].into_iter().find(|b| out_rate % b == 0)?;
        let base = if keep_48k { found } else { 44_100 };
        let out_rate = out_rate / found * base;
        let multiple = out_rate / base * 16;
        if NATIVE_MULTIPLES.contains(&asked) {
            let m = asked.max(multiple);
            return NATIVE_MULTIPLES.contains(&m).then(|| DsdRate::new(base, m)).flatten().map(|r| (r, modulator));
        }
        if !DOP_MULTIPLES.contains(&multiple) {
            return None;
        }
        DsdRate::new(base, multiple).map(|r| (r, modulator))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Geometry {
    pub speaker_span_mm: f64,
    pub left_distance_mm: f64,
    pub right_distance_mm: f64,
    pub head_width_mm: f64,
}

impl Default for Geometry {
    fn default() -> Self {
        Geometry { speaker_span_mm: 0.0, left_distance_mm: 0.0, right_distance_mm: 0.0, head_width_mm: 0.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlayerSettings {
    pub mode: Mode,
    pub fs_multiplier: u32,
    pub taps: usize,
    /// On Auto ([`crate::audio::ideal::is_auto`]): the shifted grid, the filter's even length (the default, as the
    /// stored rungs sat in time); off, the odd length. Nothing on a stored rung.
    pub auto_shift: bool,
    /// The filter length a stream plays while the rack is on Auto (a stream has no length to size one for): 10M or
    /// 30M as the listener chose, 0 when not asked yet — the longest installed one then.
    pub radio_taps: usize,
    pub phase: Phase,
    /// Hybrid-Phase sensitivity, −3..+3 (`LabFeatures::hp_sens`); 0 when the
    /// page does not send it. Changes the plan, not the source variant or
    /// the onset envelope, so it is not in `source_key()`.
    pub hp_sens: i8,
    /// What Hybrid-Phase hears from the instruments pack's network as well:
    /// nothing, the kicks, or the whole kit (`spatial::netkick`;
    /// `AURA_HP_NETKICK=0|kick|kit` overrides). Changes the plan only, not
    /// the source variant.
    pub hp_net: crate::spatial::netkick::NetMode,
    pub apodizing: u32,
    pub adaptive_apodizer: bool,
    pub headroom_db: f64,
    pub iir_dc_blocking: bool,
    pub subsonic_hz: u32,
    pub declip: bool,
    pub isp: bool,
    pub adaptive_headroom: bool,
    pub xtc: bool,
    pub xtc_geometry: Geometry,
    /// Cue Consistency in front of XTC (`cue::CueStage`): the switch only, a
    /// chain has the stage or does not. Its parameters are live, in no key.
    pub cue: bool,
    /// Original Ambience in front of it (`ambience::AmbienceStage`): its
    /// strength, −1 Minimal, 0 Normal, +1 Strong; None when it is off.
    pub ambience: Option<i8>,
    /// Send the convolver to the GPU when a discrete GPU is available and the
    /// CPU's predicted real-time factor is below the margin threshold.
    /// Mapped from the JS field `useGpu` (the converter's GPU checkbox, K7).
    /// Default: false (off until the user enables it).
    /// NOT included in `source_key()` — changing this does not re-prepare.
    #[serde(rename = "useGpu")]
    pub use_gpu: bool,
    /// Which upsampler plays integer ratios: a hidden switch, the way back to
    /// single-stage (no control in the interface). None = `AURA_MULTISTAGE`
    /// (Multi unless it is 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upsampler: Option<Upsampler>,
    /// PCM or DSD over DoP (`OutputFormat`); ignored in Direct mode.
    pub output: OutputFormat,
    /// DSD output of a 48 kHz family source at the 48 kHz family's DSD rate
    /// (6.144 MHz for DSD128) - for a DAC that takes it. Off (the default)
    /// it goes out at the 44.1 kHz family's (5.6448 MHz), which every DSD
    /// DAC takes (`OutputFormat::dsd_at`). Changes the stream, not the chain.
    #[serde(rename = "dsd48k")]
    pub dsd_48k: bool,
    /// The listener's EQ, when the page sends it with the rack. Played
    /// live on the output thread (`Player::set_eq`), never part of the
    /// rack: `set_settings` takes it out before it compares, so an EQ
    /// change rebuilds nothing and is in no key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eq: Option<crate::audio::converter::dsp::eq::EqState>,
    /// Output rates the device on the air refused (`player::family`): a
    /// track that would play at one of them is resampled to the other
    /// family. The player's, never the page's: kept across `set_settings`,
    /// cleared with a new device; in `source_key` when not empty.
    #[serde(skip)]
    pub refused_rates: Vec<u32>,
}

/// The hidden upsampler switch as the page sends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Upsampler {
    Single,
    Multi,
}

impl Upsampler {
    /// The upsampler a page's switch picks (the player's and the converter's
    /// alike): the switch when sent, else the environment.
    pub fn resolve(switch: Option<Upsampler>) -> UpsamplerMode {
        match switch {
            Some(Upsampler::Single) => UpsamplerMode::Single,
            Some(Upsampler::Multi) => UpsamplerMode::Multi,
            None => UpsamplerMode::from_env(),
        }
    }
}

impl Default for PlayerSettings {
    /// The converter's fresh-install defaults (1.3.x): DC, ISP, SUB15, AHR,
    /// AA and TFS on; Hybrid-Phase and XTC off; FS×8, 1M taps, −0.5 dB.
    /// Static apodizing 0: the converter's interface zeroes it while AA is
    /// on, so AA's fallback there is no apodizing at all.
    fn default() -> Self {
        PlayerSettings {
            mode: Mode::Aura,
            fs_multiplier: 8,
            taps: 1_000_000,
            auto_shift: true,
            radio_taps: 0,
            phase: Phase::Tfs,
            hp_sens: 0,
            hp_net: crate::spatial::netkick::NetMode::Kit,
            apodizing: 0,
            adaptive_apodizer: true,
            headroom_db: -0.5,
            iir_dc_blocking: false,
            subsonic_hz: 15,
            declip: true,
            isp: true,
            adaptive_headroom: true,
            xtc: false,
            xtc_geometry: Geometry::default(),
            cue: false,
            ambience: None,
            use_gpu: false,
            upsampler: None,
            output: OutputFormat::Pcm,
            dsd_48k: false,
            eq: None,
            refused_rates: Vec::new(),
        }
    }
}

impl PlayerSettings {
    /// The phase that plays from `src` up to `out`: TFS this machine can
    /// neither find nor derive (`tfs::unavailable`) plays in linear phase.
    pub fn phase_at(&self, src: u32, out: u32) -> Phase {
        match self.phase {
            Phase::Tfs if crate::audio::converter::dsp::lab::tfs::unavailable(self.taps, src, out).is_some() => Phase::Linear,
            p => p,
        }
    }

    /// The upsampler this rack plays integer ratios with: the hidden setting
    /// when the page sent one, else the environment (`AURA_MULTISTAGE`, Multi
    /// unless it is 0).
    pub fn upsampler_mode(&self) -> UpsamplerMode {
        Upsampler::resolve(self.upsampler)
    }

    /// The rack as the chain runs it: DSD output forces the FS to the DoP
    /// carrier's (`OutputFormat::forced_fs`), so a change of the output
    /// format re-prepares the chain as an FS change does. In Direct mode the
    /// output is PCM and nothing changes.
    /// PCM goes out at no FS above the device's highest
    /// (`family::device_fs`, from the rates it refused): an FS ×8 on a DAC
    /// that takes 192 kHz at most plays at ×4.
    pub fn for_output(mut self) -> PlayerSettings {
        if self.mode == Mode::Aura {
            // DoP rides a PCM stream at 44.1 kHz x the FS: a device that
            // refuses that rate carries no such DSD. The track plays PCM at
            // the asked FS within what the device takes, not DSD at a lower
            // carrier (sent as PCM to a DAC without DoP, that is noise)
            // (Anton 10.12: an AirPulse A100 asked for 705.6 kHz at DSD256
            // over and over, FS4 set). Native DSD512/1024 is no PCM rate: kept.
            if let (OutputFormat::Dsd { multiple, .. }, Some(fs)) = (self.output, self.output.forced_fs()) {
                if DOP_MULTIPLES.contains(&multiple) && self.refused_rates.contains(&(44_100 * fs)) {
                    self.output = OutputFormat::Pcm;
                }
            }
            let dop_fs = self.output.forced_fs();
            if let Some(fs) = dop_fs {
                self.fs_multiplier = fs;
            } else if let Some(top) = super::family::device_fs(&self.refused_rates) {
                self.fs_multiplier = self.fs_multiplier.min(top);
            }
        }
        self
    }

    /// The DSD rate this rack sends a stream at `out_rate` as (DoP), or None
    /// for PCM: BIT-PERFECT, the PCM format, or a rate DoP cannot carry.
    pub fn dsd_at(&self, out_rate: u32) -> Option<(DsdRate, ModulatorKind)> {
        if self.mode == Mode::Direct {
            return None;
        }
        self.output.dsd_at(out_rate, self.dsd_48k)
    }

    pub fn engine_geometry(&self) -> XtcGeometry {
        XtcGeometry {
            speaker_span_mm: self.xtc_geometry.speaker_span_mm,
            left_distance_mm: self.xtc_geometry.left_distance_mm,
            right_distance_mm: self.xtc_geometry.right_distance_mm,
            head_width_mm: self.xtc_geometry.head_width_mm,
        }
    }

    /// XTC is on only with a usable triangle — the converter's gate.
    pub fn xtc_active(&self) -> bool {
        self.xtc && self.engine_geometry().is_usable()
    }

    /// The engine settings that `prepare_audio_phase` and the filter
    /// resolution read. `out_rate` is filled in per file by prepare.
    pub fn to_engine(&self) -> ConvertSettings {
        ConvertSettings {
            out_rate: 0,
            fs_multiplier: self.fs_multiplier,
            taps: self.taps,
            auto_shift: self.auto_shift,
            precision: 0,
            custom_filter_path: None,
            // The source stages run on the CPU in the player: the GPU is
            // not guaranteed to be free while music plays, and none of them
            // is large enough to need it.
            use_gpu: false,
            use_fir_resampling: true,
            apodizing: self.apodizing,
            headroom_db: self.headroom_db,
            adaptive_apodizer: self.adaptive_apodizer,
            hybrid_phase: matches!(self.phase, Phase::Hybrid | Phase::Alpha),
            iir_dc_blocking: self.iir_dc_blocking,
            lab: LabFeatures {
                declip: self.declip,
                isp: self.isp,
                tfs_phase: self.phase == Phase::Tfs,
                continuous_alpha: self.phase == Phase::Alpha,
                adaptive_headroom: self.adaptive_headroom,
                xtc: self.xtc_active(),
                xtc_geometry: self.engine_geometry(),
                // CUE is a stage of the player's chain (`CueStage`), not here.
                cue_params: None,
                // So is Original Ambience.
                ambience_step: None,
                stage: Default::default(),
                hp_sens: self.hp_sens,
                // The player's EQ plays on the output thread, not in the chain.
                eq: None,
            },
            subsonic_hz: self.subsonic_hz,
            upsampler: self.upsampler_mode(),
            dsd: None,
            rack_sig: None,
        }
    }

    /// Everything that changes what `prepare_audio_phase` produces. Two
    /// settings with the same key share a source variant.
    pub fn source_key(&self) -> String {
        format!(
            "dc{}|dcl{}|isp{}|sub{}|apod{}|aa{}|hr{}|ahr{}|fs{}",
            self.iir_dc_blocking as u8,
            self.declip as u8,
            self.isp as u8,
            self.subsonic_hz,
            self.apodizing,
            self.adaptive_apodizer as u8,
            self.headroom_db,
            self.adaptive_headroom as u8,
            self.fs_multiplier,
        ) + &self.refused_key()
    }

    /// The device's refused rates as a key's tail (`refused_rates`): empty
    /// when there are none, so every key stays as it was.
    pub fn refused_key(&self) -> String {
        if self.refused_rates.is_empty() {
            return String::new();
        }
        let r: Vec<String> = self.refused_rates.iter().map(|r| r.to_string()).collect();
        format!("|xr{}", r.join(","))
    }

    /// The settings for the quick first variant: decode and DC removal only,
    /// so sound can start before the whole-file repairs have run.
    pub fn quick(&self) -> PlayerSettings {
        PlayerSettings {
            declip: false,
            isp: false,
            subsonic_hz: 0,
            apodizing: 0,
            adaptive_apodizer: false,
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exactly what `collectPlayerSettings()` in settings.js sends on a fresh
    /// install (XTC unmeasured: zero triangle, the geometry window's default
    /// head width). v0.1 sent the geometry in the window's own shape and the
    /// backend refused every settings change, silently, for the whole
    /// session — keep this sample in step with settings.js.
    const PAGE_PAYLOAD: &str = r#"{
        "mode": "aura", "fsMultiplier": 8, "taps": 1000000, "phase": "tfs",
        "apodizing": 0, "adaptiveApodizer": true, "headroomDb": -0.5,
        "iirDcBlocking": false, "subsonicHz": 15, "declip": true, "isp": true,
        "adaptiveHeadroom": true, "xtc": false,
        "xtcGeometry": { "speakerSpanMm": 0, "leftDistanceMm": 0,
                         "rightDistanceMm": 0, "headWidthMm": 180 }
    }"#;

    /// Original Ambience's strength from the page; absent or null is off.
    #[test]
    fn ambience_is_off_until_the_page_says_a_strength() {
        let with = |v: &str| serde_json::from_str::<PlayerSettings>(&PAGE_PAYLOAD.replacen('{', &format!("{{ \"ambience\": {v},"), 1)).unwrap().ambience;
        assert_eq!(PlayerSettings::default().ambience, None);
        assert_eq!([with("null"), with("-1"), with("0"), with("1")], [None, Some(-1), Some(0), Some(1)]);
    }

    #[test]
    fn the_page_payload_is_the_default_chain() {
        let s: PlayerSettings = serde_json::from_str(PAGE_PAYLOAD).expect("the page's JSON must deserialize");
        let want = PlayerSettings {
            xtc_geometry: Geometry { head_width_mm: 180.0, ..Geometry::default() },
            ..PlayerSettings::default()
        };
        assert_eq!(s, want);
    }

    /// Hybrid-Phase sensitivity: 0 when the page does not send it, carried
    /// into the engine settings when it does, and never in the source key.
    #[test]
    fn hp_sens_defaults_to_zero_and_reaches_the_engine() {
        let s: PlayerSettings = serde_json::from_str(PAGE_PAYLOAD).unwrap();
        assert_eq!(s.hp_sens, 0);
        assert_eq!(s.to_engine().lab.hp_sens, 0);
        let json = PAGE_PAYLOAD.replacen("\"phase\": \"tfs\"", "\"phase\": \"hybrid\", \"hpSens\": -2", 1);
        let t: PlayerSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(t.hp_sens, -2);
        assert_eq!(t.to_engine().lab.hp_sens, -2);
        assert_eq!(t.source_key(), s.source_key());
        assert!(serde_json::to_string(&t).unwrap().contains(r#""hpSens":-2"#));
    }

    /// The hidden upsampler switch: absent on a fresh page (the default and
    /// the environment decide), and when sent it wins over the environment.
    #[test]
    fn the_hidden_upsampler_switch_wins_when_sent() {
        let s: PlayerSettings = serde_json::from_str(PAGE_PAYLOAD).unwrap();
        assert_eq!(s.upsampler, None);
        assert!(!serde_json::to_string(&s).unwrap().contains("upsampler"), "not sent back when unset");
        let multi = PAGE_PAYLOAD.replace(r#""mode": "aura","#, r#""mode": "aura", "upsampler": "multi","#);
        let s: PlayerSettings = serde_json::from_str(&multi).unwrap();
        assert_eq!(s.upsampler, Some(Upsampler::Multi));
        assert_eq!(s.upsampler_mode(), UpsamplerMode::Multi);
        let single = PlayerSettings { upsampler: Some(Upsampler::Single), ..s };
        assert_eq!(single.upsampler_mode(), UpsamplerMode::Single);
    }

    /// Multistage is the default: a page (or a save from before the switch)
    /// without the field plays multistage unless `AURA_MULTISTAGE=0`; the
    /// switch, when sent, wins over the environment either way.
    #[test]
    fn the_default_is_multistage_and_single_is_the_fallback() {
        let old: PlayerSettings = serde_json::from_str(PAGE_PAYLOAD).unwrap();
        assert_eq!(old.upsampler_mode(), UpsamplerMode::from_env());
        if std::env::var_os("AURA_MULTISTAGE").is_none() {
            assert_eq!(old.upsampler_mode(), UpsamplerMode::Multi);
            assert_eq!(PlayerSettings::default().to_engine().upsampler, UpsamplerMode::Multi);
        }
        assert_eq!(Upsampler::resolve(None), UpsamplerMode::from_env());
        assert_eq!(Upsampler::resolve(Some(Upsampler::Single)), UpsamplerMode::Single);
        assert_eq!(Upsampler::resolve(Some(Upsampler::Multi)), UpsamplerMode::Multi);
        let single = PAGE_PAYLOAD.replace(r#""mode": "aura","#, r#""mode": "aura", "upsampler": "single","#);
        let s: PlayerSettings = serde_json::from_str(&single).unwrap();
        assert_eq!(s.upsampler_mode(), UpsamplerMode::Single);
        assert_eq!(s.to_engine().upsampler, UpsamplerMode::Single);
        assert!(serde_json::to_string(&s).unwrap().contains(r#""upsampler":"single""#), "kept on the way back");
    }

    /// No `output` in the payload (every page before DSD): PCM. DSD as the
    /// page sends it; the modulator may be left out.
    #[test]
    fn the_output_format_defaults_to_pcm_and_reads_dsd() {
        let s: PlayerSettings = serde_json::from_str(PAGE_PAYLOAD).unwrap();
        assert_eq!(s.output, OutputFormat::Pcm);
        let json = PAGE_PAYLOAD.replace(r#""xtc": false,"#, r#""xtc": false, "output": {"kind": "dsd", "multiple": 256, "modulator": "sdm5"},"#);
        let s: PlayerSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(s.output, OutputFormat::Dsd { multiple: 256, modulator: ModulatorKind::Sdm5 });
        let json = PAGE_PAYLOAD.replace(r#""xtc": false,"#, r#""xtc": false, "output": {"kind": "dsd", "multiple": 64},"#);
        let s: PlayerSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(s.output, OutputFormat::Dsd { multiple: 64, modulator: ModulatorKind::Sdm5 });
        let back = serde_json::to_value(OutputFormat::Pcm).unwrap();
        assert_eq!(back, serde_json::json!({ "kind": "pcm" }));
    }

    /// The settings command takes every modulator built for playback at
    /// every DoP rate it is built for, and says why it takes no other — never
    /// SDM5 in its place.
    #[test]
    fn the_output_format_check_takes_what_is_built_and_names_what_is_not() {
        use crate::audio::dsd::CATALOG;
        let dsd = |multiple, modulator| OutputFormat::Dsd { multiple, modulator };
        assert_eq!(OutputFormat::Pcm.check(), Ok(()));
        for i in CATALOG.iter() {
            for multiple in DOP_MULTIPLES {
                let rate = DsdRate::new(44_100, multiple).unwrap();
                let built = i.realtime && new_encoder(i.kind, rate.dop_carrier(), rate).is_ok();
                let got = dsd(multiple, i.kind).check();
                if built {
                    assert_eq!(got, Ok(()), "{} at DSD{multiple}", i.label);
                } else {
                    let err = got.expect_err(i.label);
                    assert!(err.starts_with("Output format: ") && err.contains(i.label), "{err}");
                }
            }
        }
        assert_eq!(dsd(256, ModulatorKind::Sdm5).check(), Ok(()));
        assert_eq!(dsd(64, ModulatorKind::Sdm7).check(), Ok(()));
        assert_eq!(dsd(64, ModulatorKind::Sdm7Wide).check(), Err("Output format: SDM7 Wide is built for DSD128 and up".into()));
        assert_eq!(dsd(256, ModulatorKind::Sdm9).check(), Err("Output format: SDM9 is built for DSD512 and up".into()));
        assert_eq!(dsd(256, ModulatorKind::Sdm9Trellis).check(), Err("Output format: SDM9 Trellis is for the converter only".into()));
        // Not built yet in this version (look-ahead lands with stage 4): named, never SDM5 instead.
        if new_encoder(ModulatorKind::Sdm7LaPlus, 176_400, DsdRate::DSD64).is_err() {
            assert_eq!(dsd(64, ModulatorKind::Sdm7LaPlus).check(), Err("Output format: SDM7 LA+ is not available in this version".into()));
        }
        assert_eq!(dsd(64, ModulatorKind::Sdm7Trellis).check(), Err("Output format: SDM7 Trellis is for the converter only".into()));
        assert_eq!(dsd(512, ModulatorKind::Sdm7).check(), Ok(()));
        assert_eq!(dsd(1024, ModulatorKind::Sdm9).check(), Ok(()));
        assert_eq!(dsd(512, ModulatorKind::Sdm5).check(), Err("Output format: SDM5 is built up to DSD256".into()));
        assert!(dsd(512, ModulatorKind::Sdm5).native_only() && !dsd(256, ModulatorKind::Sdm5).native_only());
        assert!(dsd(2048, ModulatorKind::Sdm5).check().unwrap_err().contains("DSD2048 is not offered"));
        assert!(dsd(32, ModulatorKind::Sdm5).check().unwrap_err().contains("DSD32 is not offered"));
    }

    /// DSD64/128/256 run the chain at ×4/×8/×16; PCM and BIT-PERFECT keep
    /// the rack's FS. The DSD rate follows the chain's output rate: a 48 kHz
    /// family source plays 48 kHz family DSD, a source at or above the
    /// carrier steps up; a rate DoP cannot carry is PCM.
    #[test]
    fn dsd_output_forces_the_fs_and_follows_the_output_rate() {
        let dsd = |m| PlayerSettings { output: OutputFormat::Dsd { multiple: m, modulator: ModulatorKind::Sdm5 }, ..PlayerSettings::default() };
        assert_eq!(dsd(64).for_output().fs_multiplier, 4);
        assert_eq!(dsd(128).for_output().fs_multiplier, 8);
        assert_eq!(dsd(256).for_output().fs_multiplier, 16);
        assert_eq!(PlayerSettings::default().for_output().fs_multiplier, 8);
        let direct = PlayerSettings { mode: Mode::Direct, ..dsd(64) };
        assert_eq!(direct.clone().for_output().fs_multiplier, 8);
        assert_eq!(direct.dsd_at(176_400), None);
        let s = dsd(64);
        assert_eq!(s.dsd_at(176_400), Some((DsdRate::DSD64, ModulatorKind::Sdm5)));
        assert_eq!(s.dsd_at(705_600), Some((DsdRate::DSD256, ModulatorKind::Sdm5)));
        // A 48 kHz family chain: the 44.1 kHz family's rate of the same
        // multiple (issue #8: a UD-501 played 6.144 MHz DoP as PCM noise),
        // the 48 kHz family's only when asked for.
        assert_eq!(s.dsd_at(384_000), Some((DsdRate::DSD128, ModulatorKind::Sdm5)));
        assert_eq!(s.dsd_at(192_000), Some((DsdRate::DSD64, ModulatorKind::Sdm5)));
        let keep = PlayerSettings { dsd_48k: true, ..dsd(64) };
        assert_eq!(keep.dsd_at(384_000), Some((DsdRate::new(48_000, 128).unwrap(), ModulatorKind::Sdm5)));
        assert_eq!(keep.dsd_at(352_800), Some((DsdRate::DSD128, ModulatorKind::Sdm5)));
        assert_eq!(keep.dsd_at(96_000), None); // DSD32: no
        assert_eq!(s.dsd_at(88_200), None); // DSD32: no
        assert_eq!(s.dsd_at(1_411_200), None); // DSD512: not over DoP
        assert_eq!(s.dsd_at(96_001), None);
        assert_eq!(PlayerSettings::default().dsd_at(176_400), None);
        // DSD512 and DSD1024 (natively, ASIO): the chain at ×16, the rate as
        // asked for; a source above ×16 steps up, to DSD1024 at most.
        assert_eq!(dsd(512).for_output().fs_multiplier, 16);
        assert_eq!(dsd(1024).for_output().fs_multiplier, 16);
        // A device that takes no DoP carrier's rate: PCM at the asked FS,
        // within what it takes; DSD at that FS's rate is no DoP either.
        let a100 = |m, fs| PlayerSettings { fs_multiplier: fs, refused_rates: vec![705_600, 768_000, 1_411_200, 1_536_000], ..dsd(m) };
        assert_eq!(a100(256, 4).for_output().fs_multiplier, 4);
        assert_eq!(a100(256, 16).for_output().fs_multiplier, 8);
        assert_eq!(a100(256, 4).for_output().dsd_at(176_400), None, "no DoP at a lower carrier: PCM");
        assert_eq!(a100(128, 4).for_output().fs_multiplier, 8, "352.8 kHz taken: DSD128 rides it");
        assert_eq!(a100(512, 4).for_output().fs_multiplier, 16, "native DSD is no PCM rate");
        assert_eq!(dsd(512).dsd_at(705_600), Some((DsdRate::new(44_100, 512).unwrap(), ModulatorKind::Sdm5)));
        assert_eq!(dsd(1024).dsd_at(768_000), Some((DsdRate::new(44_100, 1024).unwrap(), ModulatorKind::Sdm5)));
        let keep1024 = PlayerSettings { dsd_48k: true, ..dsd(1024) };
        assert_eq!(keep1024.dsd_at(768_000), Some((DsdRate::new(48_000, 1024).unwrap(), ModulatorKind::Sdm5)));
        assert_eq!(dsd(512).dsd_at(1_411_200), Some((DsdRate::new(44_100, 512).unwrap(), ModulatorKind::Sdm5)));
        assert_eq!(dsd(512).dsd_at(2_822_400), Some((DsdRate::new(44_100, 1024).unwrap(), ModulatorKind::Sdm5)));
        assert_eq!(dsd(1024).dsd_at(5_644_800), None);
        assert_eq!(dsd_chain_rate(DsdRate::new(44_100, 512).unwrap()), 705_600);
        assert_eq!(dsd_chain_rate(DsdRate::DSD128), 352_800);
    }

    #[test]
    fn a_partial_geometry_does_not_refuse_the_whole_payload() {
        let json = PAGE_PAYLOAD.replace(r#""headWidthMm": 180"#, r#""unknownField": 1"#);
        let s: PlayerSettings = serde_json::from_str(&json).expect("missing geometry fields default");
        assert_eq!(s.xtc_geometry.head_width_mm, 0.0);
        assert!(!s.xtc_active());
    }
}
