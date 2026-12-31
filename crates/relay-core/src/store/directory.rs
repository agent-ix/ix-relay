//! Leased authoritative local topology snapshots, resolved through Redis only.
use std::time::Duration;

use ix_trace_rs::implements;
use redis::Commands;
use serde::{Deserialize, Serialize};

use super::{LOG_CAP, MAX_MESSAGE_BYTES, PublicationFence, Relay, encode};
use crate::{Address, AgentName, Error, MachineName, Message, Registration, Result, Target};

/// A failed observer cannot extend this lease; successful sweeps renew it.
pub const DIRECTORY_LEASE: Duration = Duration::from_secs(90);

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Publication {
    pub(super) revision: u64,
    pub(super) registrations: Vec<Registration>,
}

pub(super) fn validate_entries(
    machine: &MachineName,
    registrations: &[Registration],
) -> Result<()> {
    for registration in registrations {
        let valid = registration.session_id.as_ref().is_some_and(|session| {
            let Some(address) = registration.full_address() else {
                return false;
            };
            let text = address.to_string();
            registration.machine == *machine
                && registration.name == AgentName::for_session(machine, session)
                && text.len() <= crate::MAX_LABEL_BYTES
                && text.split(':').count() == 3
                && text
                    .split(':')
                    .all(|segment| !segment.is_empty() && !segment.chars().any(char::is_control))
        });
        if !valid {
            return Err(Error::UnverifiedEnrollment {
                reason: format!("invalid genuine session ownership in directory for {machine}"),
            });
        }
    }
    Ok(())
}

/// Resolution from a fresh complete snapshot, never from legacy registrations.
#[derive(Debug)]
pub enum DirectoryRead {
    /// No unexpired snapshot; request the owning local watcher to refresh.
    Unavailable,
    /// Complete snapshot contains no verified lead at this address.
    Absent,
    /// Multiple live session associations prohibit routing.
    Ambiguous,
    /// Unique session with a proof checked again at enqueue time.
    Unique(Box<DirectoryRecipient>),
}

/// A recipient whose snapshot must still exist unchanged when enqueued.
#[derive(Debug)]
pub struct DirectoryRecipient {
    /// Verified session metadata for user-facing confirmation.
    pub registration: Registration,
    pub(super) machine: MachineName,
    pub(super) publication: String,
    revision: u64,
}

impl DirectoryRecipient {
    /// Revision of the leased observation that established the unique session.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }
}

impl Relay {
    /// Durable registration and server-clock bounds of this current directory lease.
    /// Refuses a replaced or missing publication instead of extending its TTL.
    #[implements("FR-033-AC-5", "FR-033-AC-6")]
    pub fn directory_proof_times(
        &mut self,
        receipt: &DirectoryRecipient,
    ) -> Result<Option<(Registration, i64, i64)>> {
        let key = self.keys.directory_key(&receipt.machine);
        let registry = self.keys.agents_key();
        let (raw, ttl, registration, time): (Option<String>, i64, Option<String>, (i64, i64)) =
            redis::pipe()
                .atomic()
                .get(&key)
                .cmd("PTTL")
                .arg(&key)
                .hget(&registry, receipt.registration.name.as_str())
                .cmd("TIME")
                .query(&mut self.conn)?;
        let Some(registration) =
            registration.filter(|_| ttl > 0 && raw.as_deref() == Some(&receipt.publication))
        else {
            return Ok(None);
        };
        let registration = super::decode(&registry, &registration)?;
        let now = time.0.saturating_mul(1_000).saturating_add(time.1 / 1_000);
        Ok(Some((registration, now, now.saturating_add(ttl))))
    }

    /// Allocate a globally ordered observation fence BEFORE querying Herdr.
    pub fn begin_directory_observation(&mut self, machine: &MachineName) -> Result<u64> {
        Ok(self
            .conn
            .incr(self.keys.directory_sequence_key(machine), 1)?)
    }

    /// Publish one complete topology observation. Ambiguous bindings are retained
    /// so resolution rejects them. Expiry uses Redis time, not host wall clocks.
    #[implements("FR-036-AC-9")]
    pub fn publish_directory(
        &mut self,
        machine: &MachineName,
        revision: u64,
        registrations: &[Registration],
    ) -> Result<bool> {
        self.publish_directory_with_mode(machine, revision, registrations, false)
    }

    /// Publish an incomplete socket-only projection only if no leased snapshot exists.
    /// The absence check and publication share one Redis script, so this cannot replace
    /// a complete snapshot that appeared after the caller's preliminary check.
    #[implements("FR-036-AC-9")]
    pub fn publish_directory_if_absent(
        &mut self,
        machine: &MachineName,
        revision: u64,
        registrations: &[Registration],
    ) -> Result<bool> {
        self.publish_directory_with_mode(machine, revision, registrations, true)
    }

    #[implements("FR-036-AC-9")]
    fn publish_directory_with_mode(
        &mut self,
        machine: &MachineName,
        revision: u64,
        registrations: &[Registration],
        only_if_absent: bool,
    ) -> Result<bool> {
        validate_entries(machine, registrations)?;
        // Herdr topology refreshes identify a live session but cannot inspect
        // the registering process's CODEX_HOME. Keep the last home recorded on
        // that exact Codex session when a topology-only publication omits it.
        let registered = self.agents()?.registrations;
        let registrations = preserve_codex_homes(registrations, &registered);
        let publication = Publication {
            revision,
            registrations,
        };
        // Persistent sequence also fences a delayed observation after the previous
        // leased snapshot expires. Reject any observation overtaken by a newer one.
        let accepted: bool = redis::cmd("EVAL")
            .arg(
                r#"
                if redis.call('GET', KEYS[2]) ~= ARGV[1] then return 0 end
                if ARGV[4] == '1' and redis.call('EXISTS', KEYS[1]) == 1 then return 0 end
                local committed = redis.call('GET', KEYS[3])
                if committed and tonumber(committed) >= tonumber(ARGV[1]) then return 0 end
                redis.call('SET', KEYS[1], ARGV[2], 'EX', ARGV[3])
                redis.call('SET', KEYS[3], ARGV[1])
                return 1
            "#,
            )
            .arg(3)
            .arg(self.keys.directory_key(machine))
            .arg(self.keys.directory_sequence_key(machine))
            .arg(self.keys.directory_committed_key(machine))
            .arg(revision)
            .arg(encode(&publication))
            .arg(DIRECTORY_LEASE.as_secs())
            .arg(if only_if_absent { 1 } else { 0 })
            .query(&mut self.conn)?;
        Ok(accepted)
    }

    /// Read a leased machine snapshot. No SSH or Herdr process is invoked.
    pub fn directory_recipient(&mut self, address: &Address) -> Result<DirectoryRead> {
        let machine: MachineName = address.server().parse()?;
        let Some(raw): Option<String> = self.conn.get(self.keys.directory_key(&machine))? else {
            return Ok(DirectoryRead::Unavailable);
        };
        let publication: Publication =
            serde_json::from_str(&raw).map_err(|error| Error::UnverifiedEnrollment {
                reason: format!("unreadable directory for {machine}: {error}"),
            })?;
        validate_entries(&machine, &publication.registrations)?;
        let matches: Vec<_> = publication
            .registrations
            .iter()
            .filter(|registration| registration.full_address().as_ref() == Some(address))
            .collect();
        let [registration] = matches.as_slice() else {
            return Ok(if matches.is_empty() {
                DirectoryRead::Absent
            } else {
                DirectoryRead::Ambiguous
            });
        };
        if publication
            .registrations
            .iter()
            .filter(|other| other.session_id == registration.session_id)
            .count()
            != 1
        {
            return Ok(DirectoryRead::Ambiguous);
        }
        Ok(DirectoryRead::Unique(Box::new(DirectoryRecipient {
            registration: (*registration).clone(),
            machine,
            publication: raw,
            revision: publication.revision,
        })))
    }

    /// Read verified directory entries for discovery. Expired machines return
    /// no entries; stale registration records never become discovery evidence.
    pub fn directory_entries(
        &mut self,
        machine: &MachineName,
    ) -> Result<Option<Vec<Registration>>> {
        let Some(raw): Option<String> = self.conn.get(self.keys.directory_key(machine))? else {
            return Ok(None);
        };
        let publication: Publication =
            serde_json::from_str(&raw).map_err(|error| Error::UnverifiedEnrollment {
                reason: format!("unreadable directory for {machine}: {error}"),
            })?;
        validate_entries(machine, &publication.registrations)?;
        Ok(Some(publication.registrations))
    }

    /// Whether a leased snapshot exists for this machine; payload validation
    /// still occurs on resolution or broadcast, so corruption never enables routing.
    pub fn directory_available(&mut self, machine: &MachineName) -> Result<bool> {
        Ok(self.conn.exists(self.keys.directory_key(machine))?)
    }

    /// Resolve this caller's genuine session solely from fresh relay evidence.
    /// No pane claim or mutable nickname can select a caller identity.
    pub fn directory_session(
        &mut self,
        machine: &MachineName,
        session: &crate::SessionId,
    ) -> Result<Option<Registration>> {
        let Some(raw): Option<String> = self.conn.get(self.keys.directory_key(machine))? else {
            return Ok(None);
        };
        let publication: Publication =
            serde_json::from_str(&raw).map_err(|error| Error::UnverifiedEnrollment {
                reason: format!("unreadable directory for {machine}: {error}"),
            })?;
        validate_entries(machine, &publication.registrations)?;
        let matches: Vec<_> = publication
            .registrations
            .iter()
            .filter(|registration| registration.session_id.as_ref() == Some(session))
            .collect();
        let [registration] = matches.as_slice() else {
            return Ok(None);
        };
        if registration.machine != *machine
            || registration.name != AgentName::for_session(machine, session)
            || registration.full_address().is_none()
            || publication
                .registrations
                .iter()
                .filter(|other| other.full_address() == registration.full_address())
                .count()
                != 1
        {
            return Ok(None);
        }
        Ok(Some((*registration).clone()))
    }

    /// Coalesce a cold resolution refresh request and wake a blocked watcher.
    /// Only the destination watcher refreshes its own local Herdr observation.
    #[implements("FR-033-AC-5")]
    pub fn request_directory_refresh(&mut self, machine: &MachineName) -> Result<()> {
        let _: () = redis::cmd("EVAL")
            .arg(
                "if redis.call('SET', KEYS[1], '1', 'EX', 30, 'NX') then \
                   redis.call('XADD', KEYS[2], 'MAXLEN', '~', ARGV[1], '*', \
                              'directory_refresh', ARGV[2]) \
                 end",
            )
            .arg(2)
            .arg(self.keys.directory_refresh_key(machine))
            .arg(self.keys.log_key())
            .arg(LOG_CAP)
            .arg(machine.as_str())
            .query(&mut self.conn)?;
        Ok(())
    }

    /// Consume a refresh request at the next eligible topology observation.
    pub fn take_directory_refresh(&mut self, machine: &MachineName) -> Result<bool> {
        let value: Option<String> = redis::cmd("GETDEL")
            .arg(self.keys.directory_refresh_key(machine))
            .query(&mut self.conn)?;
        Ok(value.is_some())
    }

    /// Broadcast only to unique owners in fresh directory snapshots, excluding
    /// the sender. All snapshot fences are checked before any queue is written.
    #[implements("FR-081-AC-2")]
    pub fn send_directory_broadcast(&mut self, msg: &Message) -> Result<Vec<AgentName>> {
        self.send_directory_broadcast_with_validity(msg, Default::default())
    }

    /// Broadcast with an ordinary validity measured by the Relay admission clock.
    #[implements("FR-081-AC-6")]
    pub fn send_directory_broadcast_with_validity(
        &mut self,
        msg: &Message,
        valid_for: crate::validity::ValidFor,
    ) -> Result<Vec<AgentName>> {
        Self::validate_external_message(msg)?;
        if msg.to != Target::All {
            return Err(Error::UnverifiedEnrollment {
                reason: "broadcast requires all target".into(),
            });
        }
        if msg.text.len() > MAX_MESSAGE_BYTES {
            return Err(Error::MessageTooLarge {
                len: msg.text.len(),
                max: MAX_MESSAGE_BYTES,
            });
        }
        if let Some((byte_offset, c)) = crate::text::first_unsafe(&msg.text) {
            return Err(Error::UnsafeMessageText {
                codepoint: u32::from(c),
                byte_offset,
            });
        }
        let machines: std::collections::BTreeSet<_> = self
            .agents()?
            .registrations
            .into_iter()
            .map(|registration| registration.machine)
            .collect();
        let mut proofs = Vec::new();
        let mut recipients = std::collections::BTreeSet::new();
        for machine in machines {
            let Some(raw): Option<String> = self.conn.get(self.keys.directory_key(&machine))?
            else {
                continue;
            };
            let publication: Publication =
                serde_json::from_str(&raw).map_err(|error| Error::UnverifiedEnrollment {
                    reason: format!("unreadable directory for {machine}: {error}"),
                })?;
            validate_entries(&machine, &publication.registrations)?;
            for registration in &publication.registrations {
                let Some(address) = registration.full_address() else {
                    continue;
                };
                let Some(session) = &registration.session_id else {
                    continue;
                };
                if registration.machine == machine
                    && registration.name == AgentName::for_session(&machine, session)
                    && !address.to_string().eq_ignore_ascii_case(msg.from.as_str())
                    && publication
                        .registrations
                        .iter()
                        .filter(|other| {
                            other.full_address().as_ref() == Some(&address)
                                || other.session_id == registration.session_id
                        })
                        .count()
                        == 1
                {
                    recipients.insert(registration.name.clone());
                }
            }
            proofs.push((machine, raw));
        }
        let recipients: Vec<_> = recipients.into_iter().collect();
        let publications: Vec<_> = proofs
            .into_iter()
            .map(|(machine, raw)| {
                (
                    self.keys.directory_key(&machine),
                    PublicationFence::StringEquals(raw),
                )
            })
            .collect();
        let accepted =
            self.enqueue_receipted_with_validity(msg, &recipients, &publications, None, valid_for)?;
        if !accepted {
            return Err(Error::DirectoryChanged);
        }
        Ok(recipients)
    }

    /// Atomically recheck the snapshot lease/fence and enqueue to its immutable
    /// session queue. Address replacement/expiry races fail before writing mail.
    #[implements("FR-081-AC-2")]
    pub fn send_directory(
        &mut self,
        msg: &Message,
        recipient: &DirectoryRecipient,
    ) -> Result<Vec<AgentName>> {
        self.send_directory_with_validity(msg, recipient, Default::default())
    }

    /// Send to the verified directory recipient with immutable ordinary validity.
    #[implements("FR-081-AC-6")]
    pub fn send_directory_with_validity(
        &mut self,
        msg: &Message,
        recipient: &DirectoryRecipient,
        valid_for: crate::validity::ValidFor,
    ) -> Result<Vec<AgentName>> {
        Self::validate_external_message(msg)?;
        if msg.to != Target::Agent(recipient.registration.name.clone()) {
            return Err(Error::UnverifiedEnrollment {
                reason: "message target differs from resolved session".into(),
            });
        }
        if msg.text.len() > MAX_MESSAGE_BYTES {
            return Err(Error::MessageTooLarge {
                len: msg.text.len(),
                max: MAX_MESSAGE_BYTES,
            });
        }
        if let Some((byte_offset, c)) = crate::text::first_unsafe(&msg.text) {
            return Err(Error::UnsafeMessageText {
                codepoint: u32::from(c),
                byte_offset,
            });
        }
        let address =
            recipient
                .registration
                .full_address()
                .ok_or_else(|| Error::UnverifiedEnrollment {
                    reason: "recipient has no canonical address".into(),
                })?;
        let mut stored = msg.clone();
        stored.to = Target::Agent(address.to_string().parse()?);
        let accepted = self.enqueue_receipted_with_validity(
            &stored,
            std::slice::from_ref(&recipient.registration.name),
            &[(
                self.keys.directory_key(&recipient.machine),
                PublicationFence::StringEquals(recipient.publication.clone()),
            )],
            None,
            valid_for,
        )?;
        if !accepted {
            return Err(Error::DirectoryChanged);
        }
        Ok(vec![recipient.registration.name.clone()])
    }
}

fn preserve_codex_homes(
    registrations: &[Registration],
    previous: &[Registration],
) -> Vec<Registration> {
    registrations
        .iter()
        .cloned()
        .map(|mut registration| {
            if registration.kind == "codex"
                && registration.codex_home.is_none()
                && let Some(previous) = previous.iter().find(|previous| {
                    previous.name == registration.name
                        && previous.kind == registration.kind
                        && previous.session_id == registration.session_id
                })
            {
                registration.codex_home = previous.codex_home.clone();
            }
            registration
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topology_refresh_keeps_codex_home_for_the_same_registered_session() {
        let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
            eprintln!("skipping directory-codex-home-refresh: IX_RELAY_TEST_URL unset");
            return;
        };
        let mut relay = Relay::connect(&url, std::time::Duration::from_secs(2))
            .unwrap()
            .with_prefix(format!(
                "test:{}:directory-codex-home-refresh:",
                std::process::id()
            ));
        let machine: MachineName = "host-a".parse().unwrap();
        let session: crate::SessionId = "session-codex-home".parse().unwrap();
        let previous = Registration {
            name: AgentName::for_session(&machine, &session),
            machine: machine.clone(),
            kind: "codex".into(),
            session_id: Some(session),
            cwd: None,
            codex_home: Some("/registered/codex-home".into()),
            herdr_pane: Some("w1:p1".parse().unwrap()),
            place: Some(crate::Place {
                workspace: "dev".into(),
                tab: "lane".into(),
                herdr_ids: Some(crate::HerdrPlaceIds {
                    workspace: "w1".parse().unwrap(),
                    tab: "w1:t1".parse().unwrap(),
                    pane: "w1:p1".parse().unwrap(),
                    session_id: "session-codex-home".parse().unwrap(),
                    verified_at_ms: 1,
                }),
            }),
            last_seen_ms: 1,
        };
        relay.register(&previous).unwrap();
        let first = relay.begin_directory_observation(&machine).unwrap();
        assert!(
            relay
                .publish_directory(&machine, first, std::slice::from_ref(&previous))
                .unwrap()
        );
        let mut refreshed = previous.clone();
        refreshed.codex_home = None;
        let second = relay.begin_directory_observation(&machine).unwrap();
        assert!(
            relay
                .publish_directory(&machine, second, std::slice::from_ref(&refreshed))
                .unwrap()
        );
        let address = refreshed.full_address().unwrap();
        let DirectoryRead::Unique(recipient) = relay.directory_recipient(&address).unwrap() else {
            panic!("refreshed Codex session should remain uniquely routable");
        };
        assert_eq!(
            recipient.registration.codex_home.as_deref(),
            Some(std::path::Path::new("/registered/codex-home"))
        );
    }
}
