//! Native VST2 effects are attached only through an explicit DLL selection.
//! Deserializing a project must never load executable code from a path.
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use vst::{
    editor::Editor,
    host::{Host, HostBuffer, PluginInstance, PluginLoader},
    plugin::Plugin,
};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

struct AudioHost;
impl Host for AudioHost {}
struct Instance {
    path: std::path::PathBuf,
    plugin: PluginInstance,
    channels: usize,
    rate: f32,
}
impl Drop for Instance {
    fn drop(&mut self) {
        self.plugin.suspend();
    }
}

#[derive(Clone)]
pub struct Effect(Arc<parking_lot::Mutex<Instance>>);
impl std::fmt::Debug for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VST2")
    }
}
impl PartialEq for Effect {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Parameters {
    pub uid: i32,
    pub values: Vec<f32>,
}
impl Effect {
    pub fn latency(&self) -> usize {
        self.0
            .lock()
            .plugin
            .get_info()
            .initial_delay
            .clamp(0, 480000) as usize
    }
    pub fn snapshot(&self) -> Parameters {
        let mut fx = self.0.lock();
        let info = fx.plugin.get_info();
        let params = fx.plugin.get_parameter_object();
        Parameters {
            uid: info.unique_id,
            values: (0..info.parameters)
                .map(|i| params.get_parameter(i))
                .collect(),
        }
    }
    pub fn restore(&self, settings: &Parameters) -> bool {
        let mut fx = self.0.lock();
        let info = fx.plugin.get_info();
        if settings.uid != info.unique_id || settings.values.len() != info.parameters as usize {
            return false;
        }
        let params = fx.plugin.get_parameter_object();
        for (i, &value) in settings.values.iter().enumerate() {
            params.set_parameter(i as i32, value.clamp(0., 1.));
        }
        true
    }

    pub fn load(path: &Path, rate: f32) -> Result<Self, String> {
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("dll"))
        {
            return Err("Choose a trusted Windows x64 VST 2 DLL.".into());
        }
        let mut loader = PluginLoader::load(path, Arc::new(Mutex::new(AudioHost)))
            .map_err(|e| format!("VST 2: {e:?}"))?;
        let mut plugin = loader.instance().map_err(|e| format!("VST 2: {e:?}"))?;
        plugin.init();
        let info = plugin.get_info();
        if info.inputs != info.outputs || !matches!(info.inputs, 1 | 2) {
            return Err(
                "Choose a mono or stereo audio effect with matching inputs and outputs.".into(),
            );
        }
        plugin.set_sample_rate(rate);
        plugin.set_block_size(1024);
        plugin.resume();
        Ok(Self(Arc::new(parking_lot::Mutex::new(Instance {
            path: path.to_owned(),
            plugin,
            channels: info.inputs as usize,
            rate,
        }))))
    }
    pub fn duplicate(&self) -> Result<Self, String> {
        let (path, rate, values) = {
            let mut old = self.0.lock();
            let count = old.plugin.get_info().parameters;
            let params = old.plugin.get_parameter_object();
            let values: Vec<_> = (0..count).map(|i| params.get_parameter(i)).collect();
            (old.path.clone(), old.rate, values)
        };
        let copy = Self::load(&path, rate)?;
        let params = copy.0.lock().plugin.get_parameter_object();
        for (i, value) in values.into_iter().enumerate() {
            params.set_parameter(i as i32, value);
        }
        Ok(copy)
    }
    pub fn process(&self, samples: &mut [f32], rate: f32) {
        if samples.is_empty() {
            return;
        }
        let mut fx = self.0.lock();
        if rate != fx.rate {
            fx.plugin.suspend();
            fx.plugin.set_sample_rate(rate);
            fx.plugin.resume();
            fx.rate = rate;
        }
        let n = fx.channels;
        let mut buffers = HostBuffer::new(n, n);
        let mut input = [[0f32; 1024]; 2];
        let mut output = [[0f32; 1024]; 2];
        for packet in samples.chunks_mut(2048) {
            for (i, f) in packet.chunks_exact(2).enumerate() {
                input[0][i] = if n == 1 { (f[0] + f[1]) * 0.5 } else { f[0] };
                input[1][i] = f[1];
            }
            let frames = packet.len() / 2;
            let ins = [&input[0][..frames], &input[1][..frames]];
            let [a, b] = &mut output;
            let mut outs = [&mut a[..frames], &mut b[..frames]];
            fx.plugin
                .process(&mut buffers.bind(&ins[..n], &mut outs[..n]));
            for (i, f) in packet.chunks_exact_mut(2).enumerate() {
                f[0] = output[0][i];
                f[1] = output[n - 1][i];
            }
        }
    }
}

pub struct Interface {
    pub effect: Effect,
    editor: Option<Box<dyn Editor>>,
    hwnd: HWND,
}
impl Interface {
    pub fn new(effect: Effect) -> Self {
        Self {
            effect,
            editor: None,
            hwnd: std::ptr::null_mut(),
        }
    }
    pub fn visible(&self) -> bool {
        !self.hwnd.is_null() && unsafe { IsWindow(self.hwnd) != 0 }
    }
    pub fn close(&mut self) {
        if let Some(e) = self.editor.as_mut() {
            if e.is_open() {
                e.close();
            }
        }
        if self.visible() {
            unsafe {
                DestroyWindow(self.hwnd);
            }
        }
        self.hwnd = std::ptr::null_mut();
    }
    pub fn poll(&mut self) -> bool {
        if !self.hwnd.is_null() && !self.visible() {
            self.close();
        }
        if self.visible() {
            if let Some(e) = &mut self.editor {
                e.idle();
            }
        }
        Arc::strong_count(&self.effect.0) > 1
    }
    pub fn toggle(&mut self) -> Result<(), String> {
        if self.visible() {
            self.close();
            return Ok(());
        }
        if self.editor.is_none() {
            self.editor = self.effect.0.lock().plugin.get_editor();
        }
        let err = "This plug-in does not expose a compatible editor.";
        let editor = self.editor.as_mut().ok_or(err)?;
        let (w, h) = editor.size();
        // All HWND and editor calls stay on the GPUI thread.
        unsafe {
            self.hwnd = CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                windows_sys::w!("TurtleVoice - VST 2"),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                w.clamp(320, 2400) + 24,
                h.clamp(200, 1600) + 50,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if self.hwnd.is_null() {
                return Err("Could not create the plug-in window.".into());
            }
            if !editor.open(self.hwnd) {
                self.close();
                return Err(err.into());
            }
            ShowWindow(self.hwnd, SW_SHOW);
        }
        Ok(())
    }
}
impl Drop for Interface {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires the RustAudio gain_effect test VST in TV_TEST_VST"]
fn vst_gain_effect() {
    let path = std::env::var_os("TV_TEST_VST").unwrap();
    let plugin = Effect::load(Path::new(&path), 48000.).unwrap();
    let mut data = vec![0.25; 2400];
    plugin.process(&mut data, 48000.);
    assert!(data.iter().all(|x| *x == 0.125));
    let copy = plugin.duplicate().unwrap();
    assert_ne!(plugin, copy);
    copy.0
        .lock()
        .plugin
        .get_parameter_object()
        .set_parameter(0, 0.25);
    let mut a = [1., 1.];
    let mut b = a;
    plugin.process(&mut a, 48000.);
    copy.process(&mut b, 48000.);
    assert_eq!(a, [0.5, 0.5]);
    assert_eq!(b, [0.25, 0.25]);
    assert!(copy.restore(&plugin.snapshot()));
    assert_eq!(copy.snapshot(), plugin.snapshot());
}
