use bladehelper_core::{DaemonConfig, Request, Response};
use librazer::types::{BatteryChargeLimit, FanMode, KeyboardEffect, PerfMode, Rgb};

#[test]
fn test_request_roundtrip() {
    let requests = vec![
        Request::Ping,
        Request::GetStatus,
        Request::SetPerfMode {
            mode: PerfMode::Performance,
        },
        Request::SetFan {
            mode: FanMode::Manual,
            rpm: Some(3600),
            gpu_rpm: Some(3200),
        },
        Request::SetBatteryCare {
            limit: BatteryChargeLimit::enabled(75).unwrap(),
        },
        Request::SetKeyboardColor {
            color: Rgb::new(0x40, 0x80, 0xff),
        },
        Request::SetKeyboardEffect {
            effect: KeyboardEffect::Breathing {
                color: Rgb::new(0x44, 0xd6, 0x2c),
                color2: None,
            },
        },
        Request::ProbeKeyboardEffects,
        Request::UpdateConfig {
            config: DaemonConfig::default(),
        },
        Request::RestoreExitMode,
        Request::ResumeControl,
        Request::DisplayTopologyChanged,
    ];

    for req in requests {
        let json = serde_json::to_string(&req).unwrap();
        let decoded: Request = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, req);
    }
}

#[test]
fn test_response_roundtrip() {
    let resp = Response::Error {
        message: "device not found".to_string(),
    };
    let json = serde_json::to_string(&resp).unwrap();
    let decoded: Response = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, resp);
}
