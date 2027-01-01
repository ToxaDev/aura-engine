# AuraEngine — Audiophile DSP Features & Sound Enhancements

This document covers every key audio-processing technology inside AuraEngine. It is written for readers who want to understand precisely how the engine achieves uncompromising audiophile quality, and it works equally well as a technical reference or as source material for audio-forum posts.

---

## 1. Adaptive Apodizing (Source Pre-Ring Correction)

**When it runs:** On the source, *before* upsampling — after the source repairs (Declip, intersample peak correction, the subsonic filter) and before the big FIR.

**The problem:** The overwhelming majority of modern (and classic) studio recordings at 44.1/48 kHz carry what is commonly called "digital ringing" — the Gibbs phenomenon. It originates in the studio's analogue-to-digital converter (ADC), which cuts everything above 22 kHz with a brickwall filter. That ringing is *baked into your FLAC file*. Ordinary upsamplers simply scale it up along with everything else.

**How AuraEngine solves it:**

The engine uses a **time-domain pre-ring detector** rather than a simple spectral-energy check. Concretely:

1. A 127-tap Kaiser highpass filter isolates the near-Nyquist band (0.78 × Nyquist and above) across the entire track.
2. The algorithm locates the strongest broadband attack transients in the track.
3. For each attack it measures the near-Nyquist energy in the window *just before* the onset against the local background and the attack itself.
4. A burst that precedes the attack, rises clearly above background, and correlates with (but is smaller than) the attack is classified as genuine pre-ringing.
5. The verdict is derived from the *fraction* of ringing attacks found; cutoffs are expressed relative to Nyquist, not as fixed frequency bins.

If a consistent ringing signature is present, the engine selects one of three minimum-phase apodizing FIR filters: **2 048 taps** for the "gentle" setting, or **4 096 taps** for moderate, strong, and adaptive settings. The optimal cut-off frequency (typically 19–21 kHz) is calculated from the detector's Nyquist-relative thresholds.

If no consistent pre-ringing signature is found, the source is left completely untouched — and the engine correctly falls through to the user's chosen static preset rather than silently skipping it. The `AA`/`Apod` suffix in the output filename reflects apodizing that **actually ran**, so clean-verdict files are never mislabelled.

**What changes measurably:**

Above the corrective cutoff the pre-ring the detector measured is gone; below the apodizer's band the tonal balance is identical to the source (null test: ±0.002 dB) — unless the subsonic filter is on, which by design removes everything below its corner. Whether removing it is audible depends on the recording and on who is listening — the project makes no claim about it. An apodizer that ran is named in the output filename (`AA`/`Apod`).

---

## 2. Massive 64-bit FIR Upsampling (a Filter Made for Each Track)

**When it runs:** The main process, immediately after decoding and apodizing.

**The problem:** A DAC chip interpolates in real time, so its reconstruction filter is whatever fits its silicon and latency budget — typically a few hundred to a few thousand taps, with the stopband depth and transition width that budget allows.

**How AuraEngine solves it:**

AuraEngine resamples to 384 kHz or 768 kHz ahead of what reaches the DAC rather than inside a chip's latency budget: the converter renders to a file with no deadline at all, and the player (since 1.5.0) runs the same chain on your CPU or graphics card, preparing ahead what needs the whole track. Since 2.4.7 every track runs through **Auto**, an unwindowed sinc the engine makes for it, exactly as long as the track can use ([docs/24](24-auto-filter.md)). The stored filters it keeps beside that, for the radio and for a computer that cannot keep up, are Kaiser-windowed sincs it makes on the spot, by the design of the Python toolchain they first came from:

- **`fir-optimizer` (Python):** Filter coefficients (Kaiser-windowed sinc) are designed offline using this Python toolchain. By default it uses SciPy's double-precision (f64) routines. The `--legacy-mpmath` flag switches the designer to Python's `mpmath` library, which performs the coefficient computation in **128-bit quad-precision (IEEE 754 binary128)** using all available CPU cores. That ultra-precise mathematical description of the ideal filter is then truncated and serialised to **64-bit float** — the tap count can reach **30 million**. Up to 2.4.6 these files were downloaded.

- **Rust runtime:** At conversion time the engine loads the precomputed f64 coefficients and runs them through the overlap-save convolver on the host CPU (f64, with Kahan-compensated accumulation) or the GPU (double-single f32, also Kahan-compensated). The convolver never recomputes the filter geometry — it inherits the accuracy established at design time.

**What the tap count changes:**

How steep the wall at the cutoff is, and how long a conversion takes — little else. On the magnitude response there is nothing in thirty million taps that five thousand with a wider window cannot do: the shipped 5k filter keeps the long filters' image rejection, and on music a 5k and a 30M render agree to the dither below 20.7 kHz, differing only in the last kilohertz below the source's Nyquist frequency ([docs/12 §9](12-precomputed-fir-matrix.md#short)). Nothing downstream depends on the length either. The tap count is a setting with a ceiling, not a quality claim, and nothing in this project rests on it being audible.

What the offline design buys is exactness: coefficients designed once, checked against their measured response, and applied in f64. The DAC receives a waveform that is already oversampled, so its own filter works far from the audio band.

---

## 3. Hybrid-Phase Engine (Per-Transient Phase Switching)

**When it runs:** During the FIR upsampling mixing stage.

**The problem:** Every filter has a trade-off.

- *Linear phase* has a symmetric impulse response, so energy lands both before and after every transient. What lands before it is pre-ringing: the source had nothing there. Whether it is audible is contested, and this project does not claim to have settled it — see [06-hybrid-phase-proof.md §1](06-hybrid-phase-proof.md).
- *Minimum phase* has the same magnitude response with all the energy moved past the peak, so there is no pre-ringing — at the cost of a non-linear phase response that shifts low frequencies against high ones for the whole track.

**How AuraEngine solves it:**

AuraEngine runs two parallel filter paths simultaneously (linear phase and minimum phase). The native-Rust **HPSS module** (`hpss_native.rs`, analysis taking ~50–150 ms at conversion time) performs Harmonic-Percussive Source Separation to locate kick drums, sharp transients, and vocal clicks across the track.

The phase switch itself is **binary, not a crossfade:** when a transient is detected, the engine locates a true **zero-crossing** in both channels' signals and snaps to minimum phase at that exact sample — then snaps back to linear phase at the next zero-crossing after the transient. A **20 ms debounce** prevents rapid toggling on dense material.

Critically, the switch plan is computed **once from the mid signal** `((dL + dR) / 2)` and applied identically to both channels. Before the stereo-link fix, L and R could switch up to ±5 ms apart — an interchannel timing artifact far above the ~10–20 µs audibility threshold that smeared the very transients Hybrid-Phase was supposed to sharpen. Now L and R always switch at the same sample; each channel's output remains its own independent linear or minimum-phase sample (no M/S transform is applied to the audio itself).

The onset envelope from the HPSS analysis is upsampled to the output rate using **Catmull-Rom** interpolation (C¹-continuous), eliminating the derivative kinks that caused switch-threshold jitter at the ~0.3 onset level. The `.onset_envelope.json` cache is version-tagged (`hpss_native_rust_v4`) **and** tied to a fingerprint of the source audio, so an envelope is never reused for a file that merely shares a name with the one it was computed from.

**What triggers the switch — and what does not:**

This is a detector of the **start of a sound**, not of pre-ringing. It knows nothing about the filter's transition band or how much signal energy lands in it. On music the two criteria almost always coincide, because a drum hit is both a beginning and a broadband event. On synthetic material they come apart: a steady square wave with arbitrarily steep edges produces no trigger at all, because nothing *begins*. The accurate name for the stage is "minimum phase on attacks", not "minimum phase wherever the filter would ring".

**What changes measurably:**

Inside the switching regions the output matches the minimum-phase render; outside them it is bit-identical to the linear-phase one. So ahead of the attacks that trigger the stage there is no impulse-response precursor in the output, while phase stays linear across the remaining ~85–95 % of the material. The perceptual rationale is in [DSP_MANIFESTO.md](../DSP_MANIFESTO.md) §3.1; the project makes no claim about audibility.

---

## 4. True Intersample Peak Limiting (Inter-Sample Overload Protection)

**When it runs:** At the final stage, before writing the 24-bit FLAC output.

**The problem:** Many modern tracks are mastered right up to 0 dBFS. When such a file is upsampled, the faithfully reconstructed analogue waveform between samples frequently exceeds 0 dBFS — often by +2 to +3 dB. Feeding this to a DAC chip causes hard digital clipping (flat-topped waveforms), which produces a harsh digital distortion on loud passages.

**How AuraEngine solves it:**

Following the ITU-R BS.1770-4 recommendation, AuraEngine uses **Polyphase Sinc Interpolation (4× oversampling with a Lanczos-4 window)** to locate true analogue peaks with mathematical rigour. This is a professional DSP approach that is substantially more accurate than the basic cubic splines (e.g. Catmull-Rom) found in consumer-grade software. If any reconstructed peak exceeds the ceiling, the engine applies a micro-normalisation — pulling the entire track down by the exact number of dB needed to keep the loudest intersample peak within the safe window.

**What you hear:**

No hard digital clipping. Bass on heavily limited pop and hip-hop recordings stops "choking" on quality playback hardware after upsampling.

---

## 5. Mathematical Precision Engine (Micro-Detail Preservation)

**When it runs:** Throughout the entire signal path, from decoding to final write.

**The problem:** Multi-stage digital audio processing typically accumulates rounding errors — especially in 32-bit float arithmetic on long tracks and large data arrays — leading to degradation of the quietest sounds: the loss of reverb tails, hall "air", and micro-dynamics.

**How AuraEngine solves it:**

The engine applies precision measures at every stage:

- **Lossless 24-bit decoding.** Packets are copied straight into `f64`. Integer PCM divides by 2¹⁵ / 2²³ / 2³¹ exactly, with no mantissa rounding; samples above full scale — which MP3, AAC and float WAV legitimately carry — arrive as they are rather than clipped at the door (they were clipped before 1.2.9).
- **Kahan-compensated accumulation.** FIR convolution across 30 M-tap filters uses Kahan summation in the Rust runtime (CPU: f64 accumulators; GPU: double-single f32 accumulators), reducing floating-point error by roughly two orders of magnitude compared to a naive accumulate loop.
- **Cubic Sinc interpolation and DC blocking.** The upsampling stage uses cubic sinc interpolation for sub-sample precision; before any processing, each channel's mean is subtracted — a source's constant DC offset. Only the constant: slow drift and infrasound pass through it untouched.
- **Subsonic filter (since 1.2.8; on by default at 15 Hz since 1.3.0).** A linear-phase FIR high-pass at the source rate, after the source repairs — and, since 1.3.3, a second time at the output rate after the ISP output limiter, whose gain dips would otherwise put infrasonic products back under the corner. Flat within 0.01 dB from the chosen corner up — 20, 15 or 10 Hz — and at least 100 dB down from half the corner to DC. Above the corner nothing moves in level or in time, which is the reason it is a linear-phase FIR run with look-ahead — over the whole track in the converter and in the player's preparation of a file, and with a delay of half its length on a live radio stream — rather than an ordinary playback high-pass, which cannot promise that. It is there to protect speakers from infrasound and drift a disc can carry (one CD in the Audio Science Review thread had a component near 1 Hz at about 1 % of full scale); it is not a sound improvement, and no audibility is claimed. The output filename carries `SUB20` / `SUB15` / `SUB10`. Details: [docs/05 §5a](05-converter-pipeline.md#subsonic-filter).
- **64-bit HPSS analysis.** The transient detection module (implemented natively in Rust in `hpss_native.rs`) runs entirely in double precision, including the median filters, capturing transients down to SNR −60 dBFS.
- **Independent per-channel dither.** Left and right channels draw from separate `SmallRng` streams (`dither.rs`), so their dither noise floors are uncorrelated. The previous shared stream correlated both channels' dither toward the phantom centre, subtly damaging the noise floor imaging.
- **Post-quantisation clamp.** Output is clamped to ±(1 − q_step) after the Wannamaker-9 noise-shaper feedback, so a shaper excursion can never produce a sample code outside the 24-bit range. Error feedback still uses the unclamped value so the shaper remains stable.

**What you hear:**

Not one subtle nuance — room acoustics, cymbal decay, string after-ring — is buried in quantisation noise or mathematical drift. Full dynamic range is preserved from the first decode to the final sample.

---

## Summary for Audio Forums

Unlike typical upsampling software, AuraEngine is a professional DSP pipeline — rendered to a file, or played live through the same chain — that:

1. **Corrects ADC pre-ringing at the source** (Adaptive Apodizing) — using a time-domain detector that distinguishes genuine pre-ringing from naturally bright material, with 2 048- or 4 096-tap minimum-phase correction filters.
2. **Performs ultra-precise 64-bit convolution** (up to 30 M-tap FIR) using filter coefficients that were designed offline in 128-bit quad-precision by the `fir-optimizer` Python toolchain, then truncated to f64 for the Rust runtime.
3. **Intelligently navigates the linear/minimum-phase trade-off** by snapping between them at zero-crossings on transients, with stereo-linked switching so L and R always move together (Hybrid-Phase Engine).
4. **Protects your DAC from intersample overloads** via polyphase sinc true-peak detection conforming to ITU-R BS.1770-4 (True Peak Limiter).
5. **Guarantees mathematical integrity across the entire graph** through Kahan-compensated accumulators, 64-bit spectral analysis, independent per-channel dither, and lossless 24-bit decode (Precision Engine).
6. **Lets you hear it first** — since 1.5.0 the same chain plays in real time, on files and on internet radio, with badges that say which stages are already in the sound ([docs/19](19-player-and-radio.md)).

*The result: crystalline, natural, and "alive" analogue presentation from your existing digital library.*
