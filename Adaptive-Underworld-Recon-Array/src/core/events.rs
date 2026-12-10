// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Typed event bus connecting tactical subsystems and the UI.

//! Typed cross-subsystem event bus (`AppEvent` / `EventBus`) built on `crossbeam-channel`.

use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};

/// Cross-subsystem domain and UI coordination events published on [`EventBus`].
#[derive(Debug, Clone)]
pub enum AppEvent {
    PilotLocationChanged {
        system_name: String,
        system_id: Option<i64>,
    },
    IntelThreatDetected {
        system_name: String,
        threat_level: String,
        hops: Option<usize>,
        summary: String,
    },
    FocusSystemOnMap {
        system_name: String,
    },
    ImportEftToFitting {
        eft_text: String,
    },
    JoinMumbleChannel {
        channel_path: String,
    },
    SendDScanToHostileComp {
        raw_text: String,
    },
    XmppPingReceived {
        urgency: String,
        sender: String,
        body: String,
    },
    FittingCalculated {
        ship_name: String,
        fit_name: String,
        omni_ehp: f64,
        total_dps: f64,
        cap_stable: bool,
        cpu_pct: f64,
        pg_pct: f64,
    },
    IntelStaleExpired {
        system_name: String,
    },
    StatusMessage(String),
}

/// Bounded, lock-free MPSC event bus connecting tactical subsystems and the UI.
pub struct EventBus {
    tx: Sender<AppEvent>,
    rx: Receiver<AppEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    /// Create a new bounded [`EventBus`] with capacity for 1,024 pending events.
    pub fn new() -> Self {
        let (tx, rx) = bounded(1024);
        Self { tx, rx }
    }

    /// Publish an event without blocking; drops the event with a diagnostic log if full.
    pub fn publish(&self, event: AppEvent) {
        if let Err(TrySendError::Full(_)) = self.tx.try_send(event) {
            eprintln!("[AURA] EventBus overflow (capacity 1024): dropping event");
        }
    }

    /// Drain all currently queued events into the caller-supplied buffer `out`.
    pub fn drain_into(&self, out: &mut Vec<AppEvent>) {
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
    }

    /// Drain and return all currently queued events as a new [`Vec`].
    pub fn drain(&self) -> Vec<AppEvent> {
        let mut events = Vec::new();
        self.drain_into(&mut events);
        events
    }
}
