//! hdg-share : reçoit ce qu'un téléphone envoie avec LocalSend.
//!
//! `protocol` parle LocalSend et ne connaît ni bureau, ni réglage. `agent` est le service de session. `cli`,
//! `doctor` et la fenêtre sont ses clients, par une socket.

pub mod cli;

mod agent;
mod doctor;
mod gui;
mod ipc;
mod model;
mod paths;
mod protocol;
mod settings;
mod store;
mod text;
