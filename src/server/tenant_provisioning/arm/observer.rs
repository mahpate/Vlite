//! A separate management credential for one read-only inventory session.
//! Neither ARM readbacks nor a configured timeout attest source freshness.
use super::{ArmClient, BASE, IDENTITY_API_VERSION, IdentitySource, ManagementSubject, claims};
use crate::server::ApiError;
use crate::server::tenant_provisioning::aca::{
    self,
    evidence::{
        Binding, Subject,
        providers::{ArmGet, Observer},
        unproven,
    },
};
use reqwest::Url;
use std::cell::OnceCell;

pub(in crate::server::tenant_provisioning) struct Reads {
    client: ArmClient,
    observer: Observer,
    binding: Binding,
    subject: OnceCell<ManagementSubject>,
}

impl Reads {
    #[allow(dead_code)] // Not enabled in the worker without independent freshness evidence.
    pub(in crate::server::tenant_provisioning) fn connect(
        observer: &Observer,
        binding: &Binding,
    ) -> Result<Self, ApiError> {
        Self::open(observer, binding, BASE, IdentitySource::from_env(), false)
    }

    #[cfg(test)]
    pub(super) fn for_test(
        observer: &Observer,
        binding: &Binding,
        base: &str,
    ) -> Result<Self, ApiError> {
        Self::open(
            observer,
            binding,
            base,
            IdentitySource::Platform {
                endpoint: format!("{base}/msi/token"),
                header: "hdr-secret".into(),
            },
            true,
        )
    }

    fn open(
        observer: &Observer,
        binding: &Binding,
        base: &str,
        source: IdentitySource,
        no_proxy: bool,
    ) -> Result<Self, ApiError> {
        if !observer.covers(binding) {
            return Err(unproven());
        }
        let client = ArmClient::with_base(
            base,
            Default::default(),
            source,
            Some(observer.identity.client_id.clone()),
            no_proxy,
        )?;
        Ok(Self {
            client,
            observer: observer.clone(),
            binding: binding.clone(),
            subject: OnceCell::new(),
        })
    }

    // The token may refresh between pages. Never combine different subjects
    // into one observation, even if both can read the same resources.
    fn credential(&self) -> Result<(String, ManagementSubject), ApiError> {
        let token = self.client.token().ok_or_else(unproven)?;
        let claims = claims(&token).ok_or_else(unproven)?;
        let subject = ManagementSubject::from_claims(&claims).ok_or_else(unproven)?;
        let mut identified = false;
        for key in ["appid", "azp"] {
            if let Some(value) = aca::at(&claims, &[key]).map_err(|_| unproven())? {
                if !value
                    .as_str()
                    .is_some_and(|id| id.eq_ignore_ascii_case(&self.observer.identity.client_id))
                {
                    return Err(unproven());
                }
                identified = true;
            }
        }
        if !identified || self.subject.get().is_some_and(|pinned| pinned != &subject) {
            return Err(unproven());
        }
        Ok((token, subject))
    }
}

impl ArmGet for Reads {
    fn identity(&self) -> Result<Subject, ApiError> {
        let (token, subject) = self.credential()?;
        let identity = &self.observer.identity;
        let url = self
            .client
            .url_version(&identity.resource_id, "", IDENTITY_API_VERSION);
        let found = self
            .client
            .fetch(&url, &token, None)
            .filter(|reply| reply.status == 200)
            .and_then(|reply| reply.json())
            .ok_or_else(unproven)?;
        if ManagementSubject::mapped(&found, identity).as_ref() != Some(&subject) {
            return Err(unproven());
        }
        let pinned = self.subject.get_or_init(|| subject);
        Ok(Subject {
            identity: identity.clone(),
            directory_tenant: pinned.directory.clone(),
            principal: pinned.object.clone(),
        })
    }

    fn get(&self, url: &Url) -> Result<(u16, Vec<u8>), ApiError> {
        let pinned = self.subject.get().ok_or_else(unproven)?;
        if !self.observer.allows(&self.binding, &pinned.object, url) {
            return Err(unproven());
        }
        let (token, _) = self.credential()?;
        let mut target = self.client.base.clone();
        target.set_path(url.path());
        target.set_query(url.query());
        let reply = self
            .client
            .fetch(&target, &token, None)
            .ok_or_else(unproven)?;
        Ok((reply.status, reply.body.ok_or_else(unproven)?))
    }
}
