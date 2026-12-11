use std::{
    cell::{Cell, RefCell},
    os::fd::{AsFd, OwnedFd},
    sync::Arc,
};

use adw::{prelude::*, subclass::prelude::*};
use ashpd::{
    WindowIdentifier,
    desktop::{
        PersistMode, Session,
        clipboard::Clipboard,
        remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions},
        screencast::{
            AudioType, CursorMode, ExcludeSelfMode, MediaType, Screencast, SelectSourcesOptions,
            SourceType, Stream,
        },
    },
};
use futures_util::lock::Mutex;
use gtk::glib::{self, clone};

use crate::{
    portals::{desktop::screencast::checked_audio_types, spawn_tokio},
    widgets::{AudioLevel, PortalPage, PortalPageExt, PortalPageImpl},
};

mod imp {
    use super::*;
    use crate::portals::desktop::screencast::{
        available_audio_types, available_types, set_audio_checks_sensitive,
    };

    #[derive(Debug, Default, gtk::CompositeTemplate)]
    #[template(resource = "/com/belmoussaoui/ashpd/demo/remote_desktop.ui")]
    pub struct RemoteDesktopPage {
        #[template_child]
        pub response_group: TemplateChild<adw::PreferencesGroup>,
        pub session: Arc<Mutex<Option<Session<RemoteDesktop>>>>,
        #[template_child]
        pub screencast_switch: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub multiple_switch: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub keyboard_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub pointer_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub touchscreen_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub monitor_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub window_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub virtual_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub cursor_mode_combo: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub persist_mode_combo: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub audio_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub system_audio_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub application_audio_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub exclude_self_switch: TemplateChild<adw::SwitchRow>,
        pub session_token: Arc<Mutex<Option<String>>>,
        /// Whether the portal offers any audio type.
        pub audio_offered: Cell<bool>,
        pub audio_rows: RefCell<Vec<(adw::ActionRow, AudioLevel)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RemoteDesktopPage {
        const NAME: &'static str = "RemoteDesktopPage";
        type Type = super::RemoteDesktopPage;
        type ParentType = PortalPage;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action_async("remote_desktop.start", None, |page, _, _| async move {
                page.start_session().await;
            });
            klass.install_action_async("remote_desktop.stop", None, |page, _, _| async move {
                page.stop_session().await;
                page.info("Remote desktop session stopped");
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }
    impl ObjectImpl for RemoteDesktopPage {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.action_set_enabled("remote_desktop.stop", false);
            self.screencast_switch.connect_active_notify(clone!(
                #[weak]
                obj,
                move |_| obj.update_audio_rows()
            ));
        }
    }
    impl WidgetImpl for RemoteDesktopPage {
        fn map(&self) {
            let widget = self.obj();
            glib::spawn_future_local(clone!(
                #[weak]
                widget,
                async move {
                    let imp = widget.imp();
                    if let Ok((cursor_modes, source_types)) = available_types().await {
                        imp.virtual_check
                            .set_sensitive(source_types.contains(SourceType::VIRTUAL));
                        imp.monitor_check
                            .set_sensitive(source_types.contains(SourceType::MONITOR));
                        imp.window_check
                            .set_sensitive(source_types.contains(SourceType::WINDOW));
                        let model = gtk::StringList::default();
                        if cursor_modes.contains(CursorMode::HIDDEN) {
                            model.append("Hidden");
                        }
                        if cursor_modes.contains(CursorMode::METADATA) {
                            model.append("Metadata");
                        }
                        if cursor_modes.contains(CursorMode::EMBEDDED) {
                            model.append("Embedded");
                        }
                        imp.cursor_mode_combo.set_model(Some(&model));
                    }

                    if let Ok((audio_types, exclude_self_modes)) = available_audio_types().await {
                        set_audio_checks_sensitive(
                            audio_types,
                            &imp.system_audio_check,
                            &imp.application_audio_check,
                        );
                        imp.audio_offered.set(
                            audio_types.intersects(AudioType::SYSTEM | AudioType::APPLICATION),
                        );
                        imp.exclude_self_switch
                            .set_visible(exclude_self_modes.contains(ExcludeSelfMode::AUDIO));
                        widget.update_audio_rows();
                    }

                    if let Ok(devices) = available_devices().await {
                        imp.touchscreen_check
                            .set_sensitive(devices.contains(DeviceType::TOUCHSCREEN));
                        imp.pointer_check
                            .set_sensitive(devices.contains(DeviceType::POINTER));
                        imp.keyboard_check
                            .set_sensitive(devices.contains(DeviceType::KEYBOARD));
                    }
                }
            ));

            widget.set_property(
                "portal-docs-url",
                "https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html",
            );

            glib::spawn_future_local(glib::clone!(
                #[weak]
                widget,
                async move {
                    if let Ok(proxy) = spawn_tokio(async { RemoteDesktop::new().await }).await {
                        widget.set_property("portal-version", proxy.version());
                    }
                }
            ));
            self.parent_map();
        }
    }
    impl BinImpl for RemoteDesktopPage {}
    impl PortalPageImpl for RemoteDesktopPage {}
}

glib::wrapper! {
    pub struct RemoteDesktopPage(ObjectSubclass<imp::RemoteDesktopPage>)
        @extends gtk::Widget, adw::Bin, PortalPage,
        @implements gtk::ConstraintTarget, gtk::Buildable, gtk::Accessible;
}

impl RemoteDesktopPage {
    /// Returns the selected DeviceType
    fn selected_devices(&self) -> DeviceType {
        let imp = self.imp();

        let mut devices = DeviceType::empty();
        if imp.keyboard_check.is_active() {
            devices.insert(DeviceType::KEYBOARD);
        }
        if imp.pointer_check.is_active() {
            devices.insert(DeviceType::POINTER);
        }
        if imp.touchscreen_check.is_active() {
            devices.insert(DeviceType::TOUCHSCREEN);
        }
        devices
    }

    /// Returns the selected SourceType
    fn selected_sources(&self) -> SourceType {
        let imp = self.imp();
        let mut sources = SourceType::empty();
        if imp.monitor_check.is_active() {
            sources.insert(SourceType::MONITOR);
        }
        if imp.window_check.is_active() {
            sources.insert(SourceType::WINDOW);
        }
        sources
    }

    fn selected_persist_mode(&self) -> PersistMode {
        match self.imp().persist_mode_combo.selected() {
            0 => PersistMode::DoNot,
            1 => PersistMode::Application,
            2 => PersistMode::ExplicitlyRevoked,
            _ => unreachable!(),
        }
    }

    fn update_audio_rows(&self) {
        let imp = self.imp();
        imp.audio_group
            .set_visible(imp.screencast_switch.is_active() && imp.audio_offered.get());
    }

    /// Returns the selected audio types, `None` when audio isn't offered.
    fn selected_audio_types(&self) -> Option<AudioType> {
        let imp = self.imp();
        imp.audio_group
            .is_visible()
            .then(|| checked_audio_types(&imp.system_audio_check, &imp.application_audio_check))
    }

    fn selected_exclude_self(&self) -> Option<ExcludeSelfMode> {
        let imp = self.imp();
        (imp.exclude_self_switch.is_visible() && imp.exclude_self_switch.is_active())
            .then_some(ExcludeSelfMode::AUDIO)
    }

    /// Returns the selected CursorMode
    fn selected_cursor_mode(&self) -> CursorMode {
        match self
            .imp()
            .cursor_mode_combo
            .selected_item()
            .and_downcast::<gtk::StringObject>()
            .unwrap()
            .string()
            .as_ref()
        {
            "Hidden" => CursorMode::HIDDEN,
            "Embedded" => CursorMode::EMBEDDED,
            "Metadata" => CursorMode::METADATA,
            _ => unreachable!(),
        }
    }

    async fn start_session(&self) {
        let imp = self.imp();

        self.action_set_enabled("remote_desktop.start", false);
        self.action_set_enabled("remote_desktop.stop", true);

        match self.remote().await {
            Ok((_selected_devices, streams, fd, session, clipboard_enabled)) => {
                imp.response_group.set_visible(true);
                if let Some(fd) = fd {
                    for stream in streams
                        .iter()
                        .filter(|stream| *stream.media_type() == MediaType::Audio)
                    {
                        let title = match stream.audio_type() {
                            Some(AudioType::SYSTEM) => "System Audio",
                            Some(AudioType::APPLICATION) => "Application Audio",
                            _ => "Audio",
                        };
                        let row = adw::ActionRow::builder().title(title).build();
                        let audio_level = AudioLevel::default();
                        audio_level.set_hexpand(true);
                        audio_level.set_valign(gtk::Align::Center);
                        audio_level.set_pipewire_node_id(fd.as_fd(), stream.pipe_wire_node_id());
                        row.add_suffix(&audio_level);
                        imp.response_group.add(&row);
                        imp.audio_rows.borrow_mut().push((row, audio_level));
                    }
                }

                if let Some(old_session) = imp.session.lock().await.replace(session) {
                    spawn_tokio(async move {
                        let _ = old_session.close().await;
                    })
                    .await;
                }
                self.action_set_enabled("remote_desktop.start", false);
                self.action_set_enabled("remote_desktop.stop", true);
                self.success(&format!(
                    "Remote desktop session started successfully (with{} Clipboard)",
                    if clipboard_enabled { "" } else { "out" }
                ));
            }
            Err(err) => {
                tracing::error!("Failed to start remote desktop session: {err}");
                self.error(&format!("Failed to start a remote desktop session: {err}"));
                self.stop_session().await;
            }
        };
    }

    async fn stop_session(&self) {
        self.action_set_enabled("remote_desktop.start", true);
        self.action_set_enabled("remote_desktop.stop", false);

        let imp = self.imp();
        for (row, audio_level) in imp.audio_rows.take() {
            audio_level.close_pipeline();
            imp.response_group.remove(&row);
        }
        if let Some(session) = imp.session.lock().await.take() {
            spawn_tokio(async move {
                let _ = session.close().await;
            })
            .await;
        }
        imp.response_group.set_visible(false);
    }

    async fn remote(
        &self,
    ) -> ashpd::Result<(
        DeviceType,
        Vec<Stream>,
        Option<OwnedFd>,
        Session<RemoteDesktop>,
        bool,
    )> {
        let imp = self.imp();
        let root = self.native().unwrap();
        let identifier = WindowIdentifier::from_native(&root).await;
        let is_screencast = imp.screencast_switch.get().is_active();
        let multiple_sources = imp.multiple_switch.is_active();
        let cursor_mode = self.selected_cursor_mode();
        let sources = self.selected_sources();
        let devices = self.selected_devices();
        let persist_mode = self.selected_persist_mode();
        let audio_types = self.selected_audio_types();
        let exclude_self = self.selected_exclude_self();
        let prev_token = imp
            .session_token
            .lock()
            .await
            .as_deref()
            .map(ToOwned::to_owned);

        self.info("Starting a remote desktop session");
        let (response_devices, response_streams, fd, session, new_token, clipboard_enabled) =
            spawn_tokio(async move {
                let proxy = RemoteDesktop::new().await?;
                let session = proxy.create_session(Default::default()).await?;

                if proxy.version() >= 2 {
                    let clipboard = Clipboard::new().await?;
                    if let Err(e) = clipboard.request(&session, Default::default()).await {
                        tracing::error!("failed to request clipboard access: {}", e);
                    }
                }

                let screencast_proxy = if is_screencast {
                    let screencast_proxy = Screencast::new().await?;
                    screencast_proxy
                        .select_sources(
                            &session,
                            SelectSourcesOptions::default()
                                .set_cursor_mode(cursor_mode)
                                .set_sources(sources)
                                .set_multiple(multiple_sources)
                                .set_restore_token(None)
                                .set_persist_mode(PersistMode::DoNot)
                                .set_audio_types(audio_types)
                                .set_exclude_self(exclude_self),
                        )
                        .await?;
                    Some(screencast_proxy)
                } else {
                    None
                };
                proxy
                    .select_devices(
                        &session,
                        SelectDevicesOptions::default()
                            .set_devices(devices)
                            .set_restore_token(prev_token.as_deref())
                            .set_persist_mode(persist_mode),
                    )
                    .await?;

                let response = proxy
                    .start(&session, identifier.as_ref(), Default::default())
                    .await?
                    .response()?;

                let has_audio = response
                    .streams()
                    .iter()
                    .any(|stream| *stream.media_type() == MediaType::Audio);
                let fd = match screencast_proxy {
                    Some(screencast_proxy) if has_audio => Some(
                        screencast_proxy
                            .open_pipe_wire_remote(&session, Default::default())
                            .await?,
                    ),
                    _ => None,
                };

                ashpd::Result::Ok((
                    response.devices(),
                    response.streams().to_owned(),
                    fd,
                    session,
                    response.restore_token().map(ToOwned::to_owned),
                    response.is_clipboard_enabled(),
                ))
            })
            .await?;

        if let Some(t) = new_token {
            imp.session_token.lock().await.replace(t.to_owned());
        }

        Ok((
            response_devices,
            response_streams,
            fd,
            session,
            clipboard_enabled,
        ))
    }
}

pub async fn available_devices() -> ashpd::Result<DeviceType> {
    spawn_tokio(async {
        let proxy = RemoteDesktop::new().await?;
        proxy.available_device_types().await
    })
    .await
}
