//! Synchronous one-in, one-out Media Foundation effect. Process decoded samples in place.
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL},
        Media::MediaFoundation::*,
    },
    core::{Ref, Result, implement},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    pub eq: [i8; 10],
    pub voice: bool,
    pub level: bool,
    pub balance: i8,
    pub delay: u16,
    pub meter: bool,
}
pub const BANDS: [f32; 10] = [
    31., 62., 125., 250., 500., 1000., 2000., 4000., 8000., 16000.,
];
pub const PRESETS: [(&str, [i8; 10]); 4] = [
    ("Flat", [0; 10]),
    ("Bass", [6, 5, 4, 2, 0, 0, 0, 0, 0, 0]),
    ("Acoustic", [2, 2, 0, -2, -1, 1, 3, 3, 2, 2]),
    ("Speech", [-5, -4, -3, 0, 2, 3, 4, 2, 0, -2]),
];

#[derive(Default)]
pub struct Control {
    pub sound: Sound,
    pub peaks: [f32; 12],
    pub samples: u64,
}
#[derive(Default)]
struct Dsp {
    settings: Option<Sound>,
    coeff: [[f32; 5]; 10],
    history: Vec<[[f32; 2]; 10]>,
    delay: Vec<f32>,
    cursor: usize,
    envelope: f32,
}
impl Dsp {
    fn run(
        &mut self,
        bytes: &mut [u8],
        rate: usize,
        ch: usize,
        float: bool,
        s: Sound,
    ) -> [f32; 12] {
        let mut peaks = [0f32; 12];
        if s == Sound::default() {
            *self = Self::default();
            return peaks;
        }
        if self.settings != Some(s) {
            self.settings = Some(s);
            self.history.resize(ch, Default::default());
            for (i, &hz) in BANDS.iter().enumerate() {
                let gain = s.eq[i] as f32
                    + if s.voice {
                        [-3., -3., -2., 0., 1., 2., 4., 3., 1., 0.][i]
                    } else {
                        0.
                    };
                self.coeff[i] = if gain == 0. || hz >= rate as f32 * 0.48 {
                    [0.; 5]
                } else {
                    let a = 10f32.powf(gain / 40.);
                    let (sn, cs) = (std::f32::consts::TAU * hz / rate as f32).sin_cos();
                    let alpha = sn / 2.8;
                    let d = 1. + alpha / a;
                    [
                        (1. + alpha * a) / d,
                        -2. * cs / d,
                        (1. - alpha * a) / d,
                        2. * cs / d,
                        -(1. - alpha / a) / d,
                    ]
                };
            }
            let delay = rate * s.delay.min(1000) as usize / 1000 * ch;
            if delay != self.delay.len() {
                self.delay = vec![0.; delay];
                self.cursor = 0;
            }
        }
        let n = if float { 4 } else { 2 };
        let count = (bytes.len() / n).max(1);
        let release = (-1. / (rate * ch) as f32 / 0.18).exp();
        for (i, b) in bytes.chunks_exact_mut(n).enumerate() {
            let c = i % ch;
            let mut x = if float {
                f32::from_le_bytes(b[..4].try_into().unwrap())
            } else {
                i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.
            };
            for (coeff, z) in self.coeff.iter().zip(&mut self.history[c]) {
                let [a, b, c, d, e] = *coeff;
                if a == 0. {
                    continue;
                }
                let y = a * x + z[0];
                z[0] = b * x + d * y + z[1];
                z[1] = c * x + e * y;
                x = y;
            }
            if s.level {
                self.envelope = (self.envelope * release).max(x.abs());
                x *= (0.35 / self.envelope.max(0.04)).sqrt().min(2.5);
            }
            if ch > 1 && c < 2 {
                x *= 1. - (s.balance as f32 / 100. * if c == 0 { 1. } else { -1. }).clamp(0., 1.);
            }
            if !self.delay.is_empty() {
                std::mem::swap(&mut self.delay[self.cursor], &mut x);
                self.cursor = (self.cursor + 1) % self.delay.len();
            }
            let j = i * 12 / count;
            peaks[j] = peaks[j].max(x.abs());
            if float {
                b.copy_from_slice(&x.clamp(-1., 1.).to_le_bytes());
            } else {
                b.copy_from_slice(&((x * 32768.) as i16).to_le_bytes());
            }
        }
        peaks
    }
}
#[derive(Default)]
struct State {
    input: Option<IMFMediaType>,
    output: Option<IMFMediaType>,
    sample: Option<IMFSample>,
    dsp: Dsp,
}
// SAFETY: MF sample and type interfaces are free-threaded, all access serialized by the transform.
unsafe impl Send for State {}
#[implement(IMFTransform)]
struct Effect {
    state: Mutex<State>,
    control: Arc<Mutex<Control>>,
}
pub fn effect(control: Arc<Mutex<Control>>) -> IMFTransform {
    Effect {
        state: Default::default(),
        control,
    }
    .into()
}
fn format_of(ty: &IMFMediaType) -> Result<(usize, usize, bool)> {
    // SAFETY: read attributes from the negotiated media type.
    unsafe {
        let sub = ty.GetGUID(&MF_MT_SUBTYPE)?;
        let rate = ty.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
        let ch = ty.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
        let bits = ty.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)?;
        if ty.GetGUID(&MF_MT_MAJOR_TYPE)? != MFMediaType_Audio
            || !(8000..=192000).contains(&rate)
            || !(1..=8).contains(&ch)
            || !((sub == MFAudioFormat_Float && bits == 32)
                || (sub == MFAudioFormat_PCM && bits == 16))
        {
            return Err(MF_E_INVALIDMEDIATYPE.into());
        }
        Ok((rate as usize, ch as usize, sub == MFAudioFormat_Float))
    }
}
impl Effect_Impl {
    fn available(&self, i: u32, input: bool) -> Result<IMFMediaType> {
        let s = self.state.lock().unwrap();
        if let Some(ty) = if input { &s.output } else { &s.input } {
            return if i == 0 {
                Ok(ty.clone())
            } else {
                Err(MF_E_NO_MORE_TYPES.into())
            };
        }
        if i > 1 {
            return Err(MF_E_NO_MORE_TYPES.into());
        }
        // SAFETY: build a partial audio type for negotiation.
        unsafe {
            let ty = MFCreateMediaType()?;
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            ty.SetGUID(
                &MF_MT_SUBTYPE,
                if i == 0 {
                    &MFAudioFormat_Float
                } else {
                    &MFAudioFormat_PCM
                },
            )?;
            Ok(ty)
        }
    }
    fn set(&self, ty: Ref<IMFMediaType>, flags: u32, input: bool) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if let Some(t) = ty.as_ref() {
            let fmt = format_of(t)?;
            if let Some(other) = if input { &s.output } else { &s.input }
                && format_of(other)? != fmt
            {
                return Err(MF_E_INVALIDMEDIATYPE.into());
            }
        }
        if flags & MFT_SET_TYPE_TEST_ONLY.0 as u32 == 0 {
            if input {
                s.input = ty.cloned();
            } else {
                s.output = ty.cloned();
            }
            s.dsp = Dsp::default();
        }
        Ok(())
    }
}
#[allow(unused_variables)]
impl IMFTransform_Impl for Effect_Impl {
    fn GetStreamLimits(
        &self,
        pdwinputminimum: *mut u32,
        pdwinputmaximum: *mut u32,
        pdwoutputminimum: *mut u32,
        pdwoutputmaximum: *mut u32,
    ) -> windows_core::Result<()> {
        // SAFETY: MF supplies four output counts.
        unsafe {
            *pdwinputminimum = 1;
            *pdwinputmaximum = 1;
            *pdwoutputminimum = 1;
            *pdwoutputmaximum = 1;
        }
        Ok(())
    }
    fn GetStreamCount(
        &self,
        pcinputstreams: *mut u32,
        pcoutputstreams: *mut u32,
    ) -> windows_core::Result<()> {
        // SAFETY: MF supplies both stream counts.
        unsafe {
            *pcinputstreams = 1;
            *pcoutputstreams = 1;
        }
        Ok(())
    }
    fn GetStreamIDs(
        &self,
        dwinputidarraysize: u32,
        pdwinputids: *mut u32,
        dwoutputidarraysize: u32,
        pdwoutputids: *mut u32,
    ) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetInputStreamInfo(
        &self,
        dwinputstreamid: u32,
        pstreaminfo: *mut MFT_INPUT_STREAM_INFO,
    ) -> windows_core::Result<()> {
        // SAFETY: caller owns the output descriptor.
        unsafe {
            *pstreaminfo = MFT_INPUT_STREAM_INFO {
                dwFlags: (MFT_INPUT_STREAM_WHOLE_SAMPLES.0 | MFT_INPUT_STREAM_PROCESSES_IN_PLACE.0)
                    as u32,
                ..Default::default()
            };
        }
        Ok(())
    }
    fn GetOutputStreamInfo(
        &self,
        dwoutputstreamid: u32,
    ) -> windows_core::Result<MFT_OUTPUT_STREAM_INFO> {
        Ok(MFT_OUTPUT_STREAM_INFO {
            dwFlags: (MFT_OUTPUT_STREAM_WHOLE_SAMPLES.0 | MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0)
                as u32,
            ..Default::default()
        })
    }
    fn GetAttributes(&self) -> windows_core::Result<IMFAttributes> {
        Err(E_NOTIMPL.into())
    }
    fn GetInputStreamAttributes(
        &self,
        dwinputstreamid: u32,
    ) -> windows_core::Result<IMFAttributes> {
        Err(E_NOTIMPL.into())
    }
    fn GetOutputStreamAttributes(
        &self,
        dwoutputstreamid: u32,
    ) -> windows_core::Result<IMFAttributes> {
        Err(E_NOTIMPL.into())
    }
    fn DeleteInputStream(&self, dwstreamid: u32) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn AddInputStreams(&self, cstreams: u32, adwstreamids: *const u32) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetInputAvailableType(
        &self,
        dwinputstreamid: u32,
        dwtypeindex: u32,
    ) -> windows_core::Result<IMFMediaType> {
        self.available(dwtypeindex, true)
    }
    fn GetOutputAvailableType(
        &self,
        dwoutputstreamid: u32,
        dwtypeindex: u32,
    ) -> windows_core::Result<IMFMediaType> {
        self.available(dwtypeindex, false)
    }
    fn SetInputType(
        &self,
        dwinputstreamid: u32,
        ptype: windows_core::Ref<IMFMediaType>,
        dwflags: u32,
    ) -> windows_core::Result<()> {
        self.set(ptype, dwflags, true)
    }
    fn SetOutputType(
        &self,
        dwoutputstreamid: u32,
        ptype: windows_core::Ref<IMFMediaType>,
        dwflags: u32,
    ) -> windows_core::Result<()> {
        self.set(ptype, dwflags, false)
    }
    fn GetInputCurrentType(&self, dwinputstreamid: u32) -> windows_core::Result<IMFMediaType> {
        self.state
            .lock()
            .unwrap()
            .input
            .clone()
            .ok_or_else(|| MF_E_TRANSFORM_TYPE_NOT_SET.into())
    }
    fn GetOutputCurrentType(&self, dwoutputstreamid: u32) -> windows_core::Result<IMFMediaType> {
        self.state
            .lock()
            .unwrap()
            .output
            .clone()
            .ok_or_else(|| MF_E_TRANSFORM_TYPE_NOT_SET.into())
    }
    fn GetInputStatus(&self, dwinputstreamid: u32) -> windows_core::Result<u32> {
        Ok(self.state.lock().unwrap().sample.is_none() as u32)
    }
    fn GetOutputStatus(&self) -> windows_core::Result<u32> {
        Ok(self.state.lock().unwrap().sample.is_some() as u32)
    }
    fn SetOutputBounds(&self, hnslowerbound: i64, hnsupperbound: i64) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn ProcessEvent(
        &self,
        dwinputstreamid: u32,
        pevent: windows_core::Ref<IMFMediaEvent>,
    ) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn ProcessMessage(
        &self,
        emessage: MFT_MESSAGE_TYPE,
        ulparam: usize,
    ) -> windows_core::Result<()> {
        if emessage == MFT_MESSAGE_COMMAND_FLUSH {
            let mut s = self.state.lock().unwrap();
            s.sample = None;
            s.dsp = Default::default();
        }
        Ok(())
    }
    fn ProcessInput(
        &self,
        dwinputstreamid: u32,
        psample: windows_core::Ref<IMFSample>,
        dwflags: u32,
    ) -> windows_core::Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.sample.is_some() {
            return Err(MF_E_NOTACCEPTING.into());
        }
        s.sample = Some(psample.ok()?.clone());
        Ok(())
    }
    fn ProcessOutput(
        &self,
        dwflags: u32,
        coutputbuffercount: u32,
        poutputsamples: *mut MFT_OUTPUT_DATA_BUFFER,
        pdwstatus: *mut u32,
    ) -> windows_core::Result<()> {
        if coutputbuffercount != 1 || poutputsamples.is_null() || pdwstatus.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let mut s = self.state.lock().unwrap();
        let sample = s.sample.take().ok_or(MF_E_TRANSFORM_NEED_MORE_INPUT)?;
        let (rate, ch, float) = format_of(s.input.as_ref().ok_or(MF_E_TRANSFORM_TYPE_NOT_SET)?)?;
        let settings = self.control.lock().unwrap().sound;
        // SAFETY: single output, in-place processing. The locked buffer stays live until Unlock.
        // Transfer our sample reference to MF in the caller's output slot.
        unsafe {
            let buf = sample.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            buf.Lock(&mut p, None, Some(&mut n))?;
            if !p.is_null() && n > 0 {
                let peaks = s.dsp.run(
                    std::slice::from_raw_parts_mut(p, n as usize),
                    rate,
                    ch,
                    float,
                    settings,
                );
                let mut c = self.control.lock().unwrap();
                c.samples += 1;
                c.peaks = peaks;
            }
            buf.Unlock()?;
            *pdwstatus = 0;
            (*poutputsamples).dwStatus = 0;
            (*poutputsamples).pSample = std::mem::ManuallyDrop::new(Some(sample));
        }
        Ok(())
    }
}

#[test]
fn stereo_delay_and_balance() {
    let mut dsp = Dsp::default();
    let mut input = [0u8; 80];
    input[..4].copy_from_slice(&[1, 64, 1, 64]);
    dsp.run(
        &mut input,
        8000,
        2,
        false,
        Sound {
            delay: 1,
            balance: 100,
            ..Default::default()
        },
    );
    assert_eq!(&input[..34], &[0; 34]);
    assert_eq!(&input[34..36], &[1, 64]);
}

#[test]
fn equaliser_boosts_the_requested_band_and_reset_is_bit_exact() {
    let input: Vec<_> = (0..4800)
        .flat_map(|i| (0.05 * (std::f32::consts::TAU * i as f32 / 48.).sin()).to_le_bytes())
        .collect();
    let mut dsp = Dsp::default();
    let mut sound = Sound::default();
    sound.eq[5] = 6;
    let mut boosted = input.clone();
    let peaks = dsp.run(&mut boosted, 48000, 1, true, sound);
    assert!((0.095..0.105).contains(&peaks[11]));
    let mut bypass = input.clone();
    dsp.run(&mut bypass, 48000, 1, true, Sound::default());
    assert_eq!(bypass, input);
}
