use super::{Env, Session};
use crate::analog::Part;
use crate::audio::AudioStatus;
use crate::circuit::{Kind, Node, Point, Wire};
use crate::workbench::analog_ui::rc_example;
use serde_json::json;

fn samples(wav: &[u8]) -> Vec<i16> {
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(&wav[20..24], &[1, 0, 1, 0]); // Mono PCM.
    assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 48_000);
    assert_eq!(&wav[34..40], b"\x10\0data");
    assert_eq!(
        u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize,
        wav.len() - 44
    );
    wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| i16::from_le_bytes(pair))
        .collect()
}

#[test]
fn headless_digital_capture_exports_the_running_speaker_and_preserves_history() {
    let mut session = Session::new();
    session.call("open_example", json!({"id": "digital:PWM tone oscillator"}));
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("speaker.wav");
    std::fs::write(&path, b"previous contents").unwrap();
    let circuit = session.editor.circuit().clone();
    let history = session.editor.session.document().undo_len();

    let absent = session.error("export_audio", json!({"path": path}));
    assert!(absent.contains("No recent speaker audio"), "{absent}");
    assert_eq!(std::fs::read(&path).unwrap(), b"previous contents");
    assert!(
        session
            .error("export_audio", json!({"path": "relative.wav"}))
            .contains("absolute")
    );

    assert_eq!(
        session.call("set_audio_capture", json!({"enabled": true}))["enabled"],
        true
    );
    session.editor.advance_clocks(0.0);
    session.editor.advance_clocks(0.050);
    let reply = session.call("export_audio", json!({"path": path}));
    let wav = std::fs::read(&path).unwrap();
    assert_eq!(
        reply,
        json!({"saved": path, "bytes": wav.len(), "format": "wav"})
    );
    assert_eq!(
        wav,
        session.editor.session.runtime().audio_monitor().recent_wav().unwrap()
    );
    let pcm = samples(&wav);
    assert!(pcm.len().abs_diff(2_400) <= 1);
    let rising = pcm
        .windows(2)
        .filter(|pair| pair[0] <= 0 && pair[1] > 0)
        .count();
    assert!((19..=23).contains(&rising), "{rising} rising edges");
    assert!(session.editor.sample.audio_status == AudioStatus::Idle);

    session.call("set_audio_capture", json!({"enabled": false}));
    session.editor.advance_clocks(0.075);
    session.call("export_audio", json!({"path": path}));
    assert_eq!(std::fs::read(&path).unwrap(), wav);
    assert_eq!(*session.editor.circuit(), circuit);
    assert_eq!(session.editor.session.document().undo_len(), history);
    assert!(!session.editor.dirty());
}

#[test]
fn capture_follows_a_new_analog_circuit_and_exports_from_the_attached_monitor() {
    let mut session = Session::new();
    session.call("set_audio_capture", json!({"enabled": true}));
    let (mut circuit, _, probe) = rc_example();
    circuit.nodes[0].analog.set_frequency(440.0);
    let at = Point(300, probe.1);
    circuit
        .nodes
        .push(Node::new(Kind::Analog(Part::Speaker), at, "Speaker"));
    circuit.wires.push(Wire(probe, at));
    session.editor.load(circuit, "Analog speaker".into(), None);
    session.editor.advance_clocks(0.050);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("analog.wav");

    let env = Env {
        ctx: &session.ctx,
        gpu: None,
        headless: false,
    };
    let window = session
        .editor
        .mcp_call(&env, "export_audio", &json!({"path": path}));
    assert_ne!(window["isError"], true, "{window}");
    let wav = std::fs::read(&path).unwrap();
    let pcm = samples(&wav);
    assert!(pcm.len().abs_diff(2_400) <= 1);
    assert!(pcm.iter().any(|&value| value > 20));
    assert!(pcm.iter().any(|&value| value < -20));
    let failed = session
        .editor
        .mcp_call(&env, "set_audio_capture", &json!({"enabled": false}));
    assert_eq!(failed["isError"], true);

    let destination = folder.path().join("directory.wav");
    std::fs::create_dir(&destination).unwrap();
    session.error("export_audio", json!({"path": destination}));
    assert!(destination.is_dir());
    assert_eq!(std::fs::read(&path).unwrap(), wav);
}
