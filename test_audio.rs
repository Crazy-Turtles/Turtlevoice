use cpal::traits::{DeviceTrait, HostTrait};

fn main() {
    let host = cpal::default_host();
    println!("Default host: {:?}", host.id());

    if let Ok(devices) = host.input_devices() {
        for device in devices {
            let name = device.to_string();
            println!("Device: {}", name);
            if let Ok(config) = device.default_input_config() {
                println!(
                    "  Default config: {:?}Hz, {}ch, {:?}",
                    config.sample_rate(),
                    config.channels(),
                    config.sample_format()
                );
            }
            if let Ok(supported) = device.supported_input_configs() {
                for cfg in supported {
                    println!(
                        "  Supported: {:?}Hz, {}ch, {:?}",
                        cfg.min_sample_rate(),
                        cfg.channels(),
                        cfg.sample_format()
                    );
                }
            }
        }
    }
}
