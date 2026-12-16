//! The monitor, never a request future, owns the cut. Snapshot and restore
//! need normal worker permits, so drain afterwards and reject any late suffix.

use super::{AuthorityError, Service, State};
use crate::server::{MAX_IN_FLIGHT, authority::Planned, backup_policy::Handle};
use std::time::Duration;

impl Service {
    pub(super) async fn advance_planned_cut(&self, timeout: Duration) -> Result<(), String> {
        let runtime = self
            .admin
            .cloud
            .get()
            .cloned()
            .ok_or("archive policy missing")?;
        let handle = Handle::new(self);
        let (observed, image) = tokio::task::spawn_blocking(move || {
            runtime.maintenance_baseline(&handle).map_err(|e| e.code)
        })
        .await
        .map_err(|_| "maintenance baseline worker failed")??;
        let permits = tokio::time::timeout(
            timeout,
            self.workers
                .clone()
                .acquire_many_owned(MAX_IN_FLIGHT as u32),
        )
        .await
        .map_err(|_| "writer did not drain")?
        .map_err(|_| "writer closed")?;
        let service = self.clone();
        tokio::task::spawn_blocking(move || {
            let _drain = permits;
            let fence = &service.writer_fence;
            let (store, claim) = fence.authority().ok_or("writer authority missing")?;
            let plan = observed.record.planned.as_deref().ok_or("no planned cut")?;
            let sequence = {
                let owner = service
                    .database
                    .write()
                    .map_err(|_| "database owner failed")?;
                let db = owner.as_ref().ok_or("database closed")?;
                if db.is_read_only()
                    || db.durability() == crate::Durability::None
                    || db
                        .lineage()
                        .map(crate::server::cloud_backup::lineage_hex)
                        .as_ref()
                        != Some(&observed.record.lineage)
                    || db
                        .maintenance_image()
                        .map_err(|_| "cannot sync and verify encrypted image")?
                        != image
                {
                    return Err("archived image differs from drained writer".to_owned());
                }
                db.sequence
            };
            if fence.state() != State::Serving {
                return Err("writer no longer serving".to_owned());
            }
            // The ETag is the one verified with the baseline, not a later
            // reread. A concurrent cancellation or publication wins the CAS.
            match plan {
                Planned::Requested { operation_id } => {
                    let result =
                        store.seal_cut(&observed, claim, operation_id, &image.0, image.1, sequence);
                    if matches!(
                        result,
                        Ok(_) | Err(AuthorityError::Unresolved | AuthorityError::Unavailable)
                    ) {
                        // A delayed PUT could still take effect. Stop this
                        // generation before returning even background permits.
                        service.workers.close();
                        fence
                            .transition(State::Fenced)
                            .map_err(|_| "writer already stopped")?;
                    }
                    result.map_err(super::describe)?;
                }
                Planned::Sealed { .. } => {
                    store
                        .retire_cut(&observed, claim, &image.0, sequence)
                        .map_err(super::describe)?;
                    fence.archive_authorized().map_err(|e| e.code)?;
                }
            }
            Ok(())
        })
        .await
        .map_err(|_| "maintenance drain worker failed")?
    }
}
