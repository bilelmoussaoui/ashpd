use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};
use zbus::message::Header;

use crate::{
    MaybeAppID, PortalError,
    backend::{
        IfaceInner,
        request::{Request, RequestImpl},
    },
    desktop::{HandleToken, Response},
    wire::{OwnedObjectPath, OwnedVariant, Type, as_variant},
    zbus::object_server::SignalEmitter,
};

#[derive(Serialize_repr, Deserialize_repr, Copy, Clone, PartialEq, Eq, Debug, Type)]
#[repr(u32)]
pub enum Activity {
    Forbid = 0,
    Allow = 1,
    AllowInstance = 2,
}

#[derive(Debug, Serialize, Type)]
#[zbus(signature = "dict")]
pub struct Background {
    #[serde(with = "as_variant")]
    result: Activity,
}

impl Background {
    pub fn new(activity: Activity) -> Self {
        Self { result: activity }
    }
}

#[derive(Serialize_repr, Copy, Clone, PartialEq, Eq, Debug, Type)]
#[repr(u32)]
pub enum AppState {
    Background = 0,
    Running = 1,
    Active = 2,
}

impl From<AppState> for OwnedVariant {
    fn from(value: AppState) -> Self {
        (value as u32).into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Type)]
pub struct AutoStartFlags(u32);

bitflags::bitflags! {
    impl AutoStartFlags: u32 {
        const DBUS_ACTIVATION = 1;
    }
}

#[async_trait]
pub trait BackgroundSignalEmitter: Send + Sync {
    #[doc(alias = "RunningApplicationsChanged")]
    async fn emit_changed(&self) -> zbus::Result<()>;
}

#[async_trait]
pub trait BackgroundImpl: RequestImpl {
    #[doc(alias = "GetAppState")]
    async fn get_app_state(&self) -> Result<HashMap<MaybeAppID, AppState>, PortalError>;

    #[doc(alias = "NotifyBackground")]
    async fn notify_background(
        &self,
        token: HandleToken,
        app_id: MaybeAppID,
        name: &str,
    ) -> Result<Background, PortalError>;

    #[doc(alias = "EnableAutostart")]
    async fn enable_autostart(
        &self,
        app_id: MaybeAppID,
        enable: bool,
        commandline: Vec<String>,
        flags: AutoStartFlags,
    ) -> Result<bool, PortalError>;

    // Set the signal emitter, allowing to notify of changes.
    fn set_signal_emitter(&mut self, signal_emitter: Arc<dyn BackgroundSignalEmitter>);
}

pub(crate) struct BackgroundInterface {
    imp: Arc<dyn BackgroundImpl>,
    inner: IfaceInner,
}

impl BackgroundInterface {
    pub fn new(imp: Arc<dyn BackgroundImpl>, inner: IfaceInner) -> Self {
        Self { imp, inner }
    }

    pub async fn changed(&self) -> zbus::Result<()> {
        let object_server = self.inner.cnx.object_server();
        let iface_ref = object_server
            .interface::<_, Self>(crate::proxy::DESKTOP_PATH)
            .await?;
        Self::running_applications_changed(iface_ref.signal_emitter()).await
    }
}

#[async_trait]
impl BackgroundSignalEmitter for BackgroundInterface {
    async fn emit_changed(&self) -> zbus::Result<()> {
        self.changed().await
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Background")]
impl BackgroundInterface {
    #[zbus(property(emits_changed_signal = "const"), name = "version")]
    fn version(&self) -> u32 {
        2
    }

    #[zbus(out_args("apps"))]
    async fn get_app_state(
        &self,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<HashMap<MaybeAppID, OwnedVariant>, PortalError> {
        self.inner
            .caller_authorization
            .authorize(&self.inner.cnx, &header)
            .await?;
        #[cfg(feature = "tracing")]
        tracing::debug!("Background::GetAppState");

        let response = self.imp.get_app_state().await;

        #[cfg(feature = "tracing")]
        tracing::debug!("Background::GetAppState returned {:#?}", response);
        response.map(|apps| {
            apps.into_iter()
                .map(|(app_id, state)| (app_id, OwnedVariant::from(state)))
                .collect()
        })
    }

    #[zbus(out_args("response", "results"))]
    async fn notify_background(
        &self,
        handle: OwnedObjectPath,
        app_id: MaybeAppID,
        name: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<Response<Background>, PortalError> {
        self.inner
            .caller_authorization
            .authorize(&self.inner.cnx, &header)
            .await?;
        let imp = Arc::clone(&self.imp);

        Request::spawn(
            "Background::NotifyBackground",
            &self.inner,
            handle.clone(),
            Arc::clone(&self.imp),
            async move {
                imp.notify_background(HandleToken::try_from(&handle).unwrap(), app_id, &name)
                    .await
            },
        )
        .await
    }

    #[zbus(out_args("result"))]
    async fn enable_autostart(
        &self,
        app_id: MaybeAppID,
        enable: bool,
        commandline: Vec<String>,
        flags: AutoStartFlags,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<bool, PortalError> {
        self.inner
            .caller_authorization
            .authorize(&self.inner.cnx, &header)
            .await?;
        #[cfg(feature = "tracing")]
        tracing::debug!("Background::EnableAutostart");

        let response = self
            .imp
            .enable_autostart(app_id, enable, commandline, flags)
            .await;

        #[cfg(feature = "tracing")]
        tracing::debug!("Background::EnableAutostart returned {:#?}", response);
        response
    }

    #[zbus(signal)]
    async fn running_applications_changed(signal_ctxt: &SignalEmitter<'_>) -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use zbus::{
        OwnedVariant, Type,
        wire::{LE, serialized::Context, to_bytes},
    };

    use super::*;

    #[test]
    fn app_state_is_sent_as_variant() {
        assert_eq!(
            <HashMap<MaybeAppID, OwnedVariant>>::SIGNATURE.to_string(),
            "a{sv}"
        );

        let apps: HashMap<MaybeAppID, OwnedVariant> = HashMap::from([(
            MaybeAppID::from("org.example.Background"),
            AppState::Background.into(),
        )]);
        let encoded = to_bytes(Context::new(LE, 0), &apps).unwrap();
        let decoded: HashMap<String, OwnedVariant> = encoded.deserialize().unwrap().0;

        assert_eq!(
            u32::try_from(&decoded["org.example.Background"]).unwrap(),
            0
        );
    }
}
