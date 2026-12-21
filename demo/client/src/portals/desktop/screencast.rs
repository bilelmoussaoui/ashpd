use std::{
    os::fd::{AsFd, OwnedFd},
    sync::Arc,
};

use adw::{prelude::*, subclass::prelude::*};
use ashpd::{
    WindowIdentifier,
    desktop::{
        PersistMode, Session,
        screencast::{
            AudioType, CursorMode, ExcludeSelfMode, MediaType, Screencast, SelectSourcesOptions,
            SourceType, Stream,
        },
    },
};
use futures_util::lock::Mutex;
use gtk::glib::{self, clone};

use crate::{
    portals::spawn_tokio,
    widgets::{AudioLevel, CameraPaintable, PortalPage, PortalPageExt, PortalPageImpl},
};

mod imp {
    use super::*;

    #[derive(Debug, Default, gtk::CompositeTemplate)]
    #[template(resource = "/com/belmoussaoui/ashpd/demo/screencast.ui")]
    pub struct ScreenCastPage {
        #[template_child]
        pub streams_carousel: TemplateChild<adw::Carousel>,
        #[template_child]
        pub response_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub multiple_switch: TemplateChild<adw::SwitchRow>,
        pub session: Arc<Mutex<Option<Session<Screencast>>>>,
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
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ScreenCastPage {
        const NAME: &'static str = "ScreenCastPage";
        type Type = super::ScreenCastPage;
        type ParentType = PortalPage;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action_async("screencast.start", None, |page, _, _| async move {
                page.start_session().await;
            });
            klass.install_action_async("screencast.stop", None, |page, _, _| async move {
                page.stop_session().await;
                page.info("Screen cast session stopped");
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }
    impl ObjectImpl for ScreenCastPage {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().action_set_enabled("screencast.stop", false);
        }
    }
    impl WidgetImpl for ScreenCastPage {
        fn map(&self) {
            let widget = self.obj();
            glib::spawn_future_local(clone!(
                #[weak]
                widget,
                async move {
                    let imp = widget.imp();
                    if let Ok((audio_types, exclude_self_modes)) = available_audio_types().await {
                        widget.set_available_audio_types(audio_types, exclude_self_modes);
                    }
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
                }
            ));

            widget.set_property(
                "portal-docs-url",
                "https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html",
            );

            glib::spawn_future_local(glib::clone!(
                #[weak]
                widget,
                async move {
                    if let Ok(proxy) = spawn_tokio(async { Screencast::new().await }).await {
                        widget.set_property("portal-version", proxy.version());
                    }
                }
            ));
            self.parent_map();
        }
    }
    impl BinImpl for ScreenCastPage {}
    impl PortalPageImpl for ScreenCastPage {}
}

glib::wrapper! {
    pub struct ScreenCastPage(ObjectSubclass<imp::ScreenCastPage>)
        @extends gtk::Widget, adw::Bin, PortalPage,
        @implements gtk::ConstraintTarget, gtk::Buildable, gtk::Accessible;
}

impl ScreenCastPage {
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
        if imp.virtual_check.is_active() {
            sources.insert(SourceType::VIRTUAL);
        }
        sources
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

    fn set_available_audio_types(&self, available: AudioType, exclude_self_modes: ExcludeSelfMode) {
        let imp = self.imp();
        set_audio_checks_sensitive(
            available,
            &imp.system_audio_check,
            &imp.application_audio_check,
        );
        imp.audio_group
            .set_visible(available.intersects(AudioType::SYSTEM | AudioType::APPLICATION));
        imp.exclude_self_switch
            .set_visible(exclude_self_modes.contains(ExcludeSelfMode::AUDIO));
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

    fn selected_persist_mode(&self) -> PersistMode {
        match self.imp().persist_mode_combo.selected() {
            0 => PersistMode::DoNot,
            1 => PersistMode::Application,
            2 => PersistMode::ExplicitlyRevoked,
            _ => unreachable!(),
        }
    }

    async fn start_session(&self) {
        let imp = self.imp();
        self.action_set_enabled("screencast.start", false);
        self.action_set_enabled("screencast.stop", true);

        match self.screencast().await {
            Ok((streams, fd, session)) => {
                self.success("Screen cast session started successfully");
                let (audio_streams, video_streams): (Vec<&Stream>, Vec<&Stream>) = streams
                    .iter()
                    .partition(|stream| *stream.media_type() == MediaType::Audio);
                for stream in video_streams {
                    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    let paintable = CameraPaintable::default();
                    let picture = gtk::Picture::builder()
                        .paintable(&paintable)
                        .hexpand(true)
                        .vexpand(true)
                        .build();
                    paintable.set_pipewire_node_id(fd.as_fd(), Some(stream.pipe_wire_node_id()));
                    page.append(&picture);

                    // Audio pairs with video by mapping id.
                    if let Some(audio_stream) = audio_streams.iter().find(|audio_stream| {
                        audio_stream.mapping_id().is_some()
                            && audio_stream.mapping_id() == stream.mapping_id()
                    }) {
                        let audio_level = AudioLevel::default();
                        audio_level
                            .set_pipewire_node_id(fd.as_fd(), audio_stream.pipe_wire_node_id());
                        page.append(&audio_level);
                    }
                    imp.streams_carousel.append(&page);
                }

                imp.response_group.set_visible(true);

                if let Some(old_session) = imp.session.lock().await.replace(session) {
                    spawn_tokio(async move {
                        let _ = old_session.close().await;
                    })
                    .await;
                }
            }
            Err(err) => {
                tracing::error!("Failed to start screen cast session: {err}");
                self.error(&format!("Failed to start a screen cast session: {err}"));
                self.stop_session().await;
            }
        };
    }

    async fn stop_session(&self) {
        let imp = self.imp();

        self.action_set_enabled("screencast.start", true);
        self.action_set_enabled("screencast.stop", false);

        if let Some(session) = imp.session.lock().await.take() {
            spawn_tokio(async move {
                let _ = session.close().await;
            })
            .await;
        }
        // Each page is a stream's picture, then its audio level if any.
        while imp.streams_carousel.n_pages() > 0 {
            let page = imp.streams_carousel.nth_page(0);
            let mut child = page.first_child();
            while let Some(widget) = child {
                if let Some(paintable) = widget
                    .downcast_ref::<gtk::Picture>()
                    .and_then(|picture| picture.paintable())
                    .and_downcast::<CameraPaintable>()
                {
                    paintable.close_pipeline();
                } else if let Some(audio_level) = widget.downcast_ref::<AudioLevel>() {
                    audio_level.close_pipeline();
                }
                child = widget.next_sibling();
            }
            imp.streams_carousel.remove(&page);
        }

        imp.response_group.set_visible(false);
    }

    async fn screencast(&self) -> ashpd::Result<(Vec<Stream>, OwnedFd, Session<Screencast>)> {
        let imp = self.imp();
        let sources = self.selected_sources();
        let cursor_mode = self.selected_cursor_mode();
        let persist_mode = self.selected_persist_mode();
        let multiple = imp.multiple_switch.is_active();
        let audio_types = self.selected_audio_types();
        let exclude_self = self.selected_exclude_self();

        let root = self.native().unwrap();

        let identifier = WindowIdentifier::from_native(&root).await;
        let prev_token = imp
            .session_token
            .lock()
            .await
            .as_deref()
            .map(ToOwned::to_owned);

        self.info("Starting a screen cast session");
        let (streams, fd, session, new_token) = spawn_tokio(async move {
            let proxy = Screencast::new().await?;
            let session = proxy.create_session(Default::default()).await?;
            proxy
                .select_sources(
                    &session,
                    SelectSourcesOptions::default()
                        .set_cursor_mode(cursor_mode)
                        .set_sources(sources)
                        .set_multiple(multiple)
                        .set_restore_token(prev_token.as_deref())
                        .set_persist_mode(persist_mode)
                        .set_audio_types(audio_types)
                        .set_exclude_self(exclude_self),
                )
                .await?;
            let response = proxy
                .start(&session, identifier.as_ref(), Default::default())
                .await?
                .response()?;

            let fd = proxy
                .open_pipe_wire_remote(&session, Default::default())
                .await?;
            ashpd::Result::Ok((
                response.streams().to_owned(),
                fd,
                session,
                response.restore_token().map(ToOwned::to_owned),
            ))
        })
        .await?;
        if let Some(t) = new_token {
            imp.session_token.lock().await.replace(t.to_owned());
        }
        Ok((streams, fd, session))
    }
}

pub async fn available_types() -> ashpd::Result<(CursorMode, SourceType)> {
    spawn_tokio(async move {
        let proxy = Screencast::new().await?;

        let cursor_modes = proxy.available_cursor_modes().await?;
        let source_types = proxy.available_source_types().await?;

        ashpd::Result::Ok((cursor_modes, source_types))
    })
    .await
}

pub fn set_audio_checks_sensitive(
    available: AudioType,
    system: &gtk::CheckButton,
    application: &gtk::CheckButton,
) {
    system.set_sensitive(available.contains(AudioType::SYSTEM));
    application.set_sensitive(available.contains(AudioType::APPLICATION));
}

pub fn checked_audio_types(system: &gtk::CheckButton, application: &gtk::CheckButton) -> AudioType {
    let mut audio_types = AudioType::empty();
    for (check, audio_type) in [
        (system, AudioType::SYSTEM),
        (application, AudioType::APPLICATION),
    ] {
        if check.is_sensitive() && check.is_active() {
            audio_types.insert(audio_type);
        }
    }
    if audio_types.is_empty() {
        AudioType::NONE
    } else {
        audio_types
    }
}

pub async fn available_audio_types() -> ashpd::Result<(AudioType, ExcludeSelfMode)> {
    spawn_tokio(async move {
        let proxy = Screencast::new().await?;

        let audio_types = proxy.available_audio_types().await?;
        let exclude_self_modes = proxy.available_exclude_self_modes().await?;

        ashpd::Result::Ok((audio_types, exclude_self_modes))
    })
    .await
}
