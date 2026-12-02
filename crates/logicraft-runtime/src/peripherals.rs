use crate::circuit::{Kind, Signal};
use crate::keypad::{KEY_BITS, Tone};
use crate::sim::Simulator;
use crate::terminal::{KeyboardMode, Telnet, TelnetStatus};
use crate::uart::{Receiver, Transmitter, TxFormat};
use std::collections::HashMap;

struct Port {
    index: usize,
    key: (usize, usize),
    receive_baud: Option<u32>,
    transmit_format: Option<TxFormat>,
    matrix_keyboard: bool,
    local_echo: bool,
    network_port: u16,
    tx: Transmitter,
    rx: Receiver,
    telnet: Option<Telnet>,
}

impl Port {
    fn receive_level(&self, sim: &Simulator) -> Option<bool> {
        sim.peripheral_input(self.index, 0).logic_level()
    }

    fn enqueue(&mut self, sim: &mut Simulator, bytes: &[u8]) -> bool {
        self.tx.queue(bytes);
        if self.local_echo {
            for &byte in bytes {
                sim.terminal_byte(self.key, byte);
            }
            return !bytes.is_empty();
        }
        false
    }
}

fn deadline_reached(deadline: Option<f64>, now: f64) -> bool {
    deadline.is_some_and(|at| (at - now).abs() < 1e-9)
}

#[derive(Default)]
pub struct Peripherals {
    ports: Vec<Port>,
    // Ordered by expanded node index.
    tones: Vec<(usize, Tone)>,
    network_input: Vec<u8>,
}

impl Peripherals {
    pub fn build(sim: &mut Simulator, previous: Self, network: bool, preserve: bool) -> Self {
        let mut available: HashMap<_, _> = previous
            .ports
            .into_iter()
            .filter_map(|port| Some((port.network_port, port.telnet?)))
            .filter(|(_, telnet)| preserve && telnet.status() != TelnetStatus::Unavailable)
            .collect();
        let mut ports = Vec::new();
        for (index, key, kind, settings) in sim.terminal_nodes() {
            let terminal = kind == Kind::Terminal;
            let transmit_format = if terminal {
                settings.tx.then_some(TxFormat::Uart(settings.baud))
            } else {
                match settings.keyboard_mode {
                    KeyboardMode::Uart => Some(TxFormat::Uart(settings.baud)),
                    KeyboardMode::Ps2 => Some(TxFormat::Ps2),
                    KeyboardMode::Matrix => None,
                }
            };
            let telnet = (terminal && settings.telnet && network).then(|| {
                available
                    .remove(&settings.port)
                    .unwrap_or_else(|| Telnet::bind(settings.port))
            });
            if terminal {
                let status = telnet.as_ref().map_or(TelnetStatus::Off, Telnet::status);
                sim.terminal_status(key, status);
            }
            ports.push(Port {
                index,
                key,
                receive_baud: (terminal && settings.rx).then_some(settings.baud),
                transmit_format,
                matrix_keyboard: kind == Kind::Keyboard
                    && settings.keyboard_mode == KeyboardMode::Matrix,
                local_echo: terminal && settings.local_echo,
                network_port: settings.port,
                tx: Transmitter::default(),
                rx: Receiver::default(),
                telnet,
            });
        }
        let tones = sim
            .tone_keypads()
            .map(|index| (index, Tone::default()))
            .collect();
        let mut rack = Self {
            ports,
            tones,
            network_input: previous.network_input,
        };
        rack.observe(sim, 0.0);
        rack
    }

    pub fn enqueue(&mut self, sim: &mut Simulator, index: usize, bytes: &[u8]) {
        self.send_keys(sim, (0, index), bytes, None);
    }

    /// Finds the device in O(P) time and O(1) scratch for P peripheral
    /// ports, excluding byte queueing and the terminal's local echo.
    pub(crate) fn send_keys(
        &mut self,
        sim: &mut Simulator,
        key: (usize, usize),
        bytes: &[u8],
        matrix: Option<u64>,
    ) -> Option<usize> {
        let port = self.ports.iter_mut().find(|port| port.key == key)?;
        if port.transmit_format.is_some() && !bytes.is_empty() {
            port.enqueue(sim, bytes);
        }
        if let Some(mask) = matrix.filter(|_| port.matrix_keyboard) {
            sim.set_source(port.index, Signal::Bits(mask, 64));
            return Some(port.index);
        }
        None
    }

    pub fn observe(&mut self, sim: &Simulator, now: f64) {
        for port in &mut self.ports {
            if let Some(baud) = port.receive_baud {
                port.rx.observe(port.receive_level(sim), now, baud);
            }
        }
    }

    /// Whether any port or tone generator depends on the time of an update.
    pub fn timed(&self) -> bool {
        !self.ports.is_empty() || !self.tones.is_empty()
    }

    pub fn arm(&mut self, now: f64) {
        for port in &mut self.ports {
            port.tx.arm(now);
        }
    }

    /// For T tone keypads, locates the generator in O(log(T + 1)) time
    /// and O(1) space. The simulator records the held key separately.
    pub fn keypad_button(
        &mut self,
        sim: &mut Simulator,
        index: usize,
        key: Option<u8>,
        now: f64,
        running: bool,
    ) {
        let Ok(slot) = self.tones.binary_search_by_key(&index, |&(candidate, _)| candidate) else {
            return;
        };
        let (_, tone) = &mut self.tones[slot];
        let key = key.filter(|&key| key < KEY_BITS);
        sim.set_tone_key(index, key);
        if key.is_some() || !running {
            tone.select(key, now);
            sim.set_keypad_pwm(index, false);
        } else {
            tone.release(now);
        }
    }

    pub fn deadline(&self) -> Option<f64> {
        self.ports
            .iter()
            .flat_map(|port| [port.rx.deadline(), port.tx.deadline()])
            .flatten()
            .chain(self.tones.iter().filter_map(|(_, tone)| tone.deadline()))
            .min_by(f64::total_cmp)
    }

    pub fn shift(&mut self, by: f64) {
        for port in &mut self.ports {
            port.rx.shift(by);
            port.tx.shift(by);
        }
        for (_, tone) in &mut self.tones {
            tone.shift(by);
        }
    }

    pub fn tick(&mut self, sim: &mut Simulator, now: f64) {
        for (index, tone) in &mut self.tones {
            if deadline_reached(tone.deadline(), now) {
                sim.set_keypad_pwm(*index, tone.tick(now));
            }
        }
        for port in &mut self.ports {
            if deadline_reached(port.rx.deadline(), now)
                && let Some(baud) = port.receive_baud
            {
                let input = port.receive_level(sim);
                if let Some(byte) = port.rx.tick(input, now, baud) {
                    if let Some(net) = &mut port.telnet {
                        net.send(byte);
                    }
                    if let Some(reply) = sim.terminal_byte(port.key, byte)
                        && port.transmit_format.is_some()
                    {
                        port.tx.queue(reply);
                        port.tx.arm(now);
                    }
                }
            }
        }
        for port in &mut self.ports {
            if deadline_reached(port.tx.deadline(), now)
                && let Some(format) = port.transmit_format
            {
                let pins = port.tx.tick(now, format);
                let data = u64::from(pins.data);
                let signal = match pins.clock {
                    Some(clock) => Signal::Bits(data | (u64::from(clock) << 1), 2),
                    None => Signal::Bits(data, 1),
                };
                sim.set_source(port.index, signal);
            }
        }
    }

    pub fn poll_network(&mut self, sim: &mut Simulator) -> bool {
        let mut changed = false;
        for port in &mut self.ports {
            if let Some(telnet) = &mut port.telnet {
                self.network_input.clear();
                telnet.poll(&mut self.network_input);
                changed |= sim.terminal_status(port.key, telnet.status());
                if !self.network_input.is_empty() && port.transmit_format.is_some() {
                    changed |= port.enqueue(sim, &self.network_input);
                }
            }
        }
        changed
    }

    pub fn network_active(&self) -> bool {
        self.ports.iter().any(|port| port.telnet.is_some())
    }
}
