use std::os::{fd::BorrowedFd, unix::io::AsRawFd};

use adw::{prelude::*, subclass::prelude::*};
use gst::prelude::*;
use gtk::glib;

/// The level shown as empty, in dB.
const MIN_DB: f64 = -60.0;

mod imp {
    use std::cell::RefCell;

    use super::*;

    #[derive(Debug, Default)]
    pub struct AudioLevel {
        pub level_bar: gtk::LevelBar,
        pub pipeline: RefCell<Option<gst::Pipeline>>,
        pub guard: RefCell<Option<gst::bus::BusWatchGuard>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AudioLevel {
        const NAME: &'static str = "AudioLevel";
        type Type = super::AudioLevel;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for AudioLevel {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            self.level_bar.set_min_value(0.0);
            self.level_bar.set_max_value(1.0);
            // One color; without an offset no fill is drawn.
            self.level_bar
                .remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_LOW));
            self.level_bar
                .remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_FULL));
            self.level_bar
                .add_offset_value(gtk::LEVEL_BAR_OFFSET_HIGH, 1.0);
            self.level_bar
                .update_property(&[gtk::accessible::Property::Label("Audio level")]);
            obj.set_child(Some(&self.level_bar));
            obj.set_margin_top(6);
        }

        fn dispose(&self) {
            self.obj().close_pipeline();
        }
    }

    impl WidgetImpl for AudioLevel {}
    impl BinImpl for AudioLevel {}
}

glib::wrapper! {
    /// A bar showing the level of a PipeWire audio stream.
    pub struct AudioLevel(ObjectSubclass<imp::AudioLevel>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl AudioLevel {
    pub fn set_pipewire_node_id(&self, fd: BorrowedFd<'_>, node_id: u32) {
        if let Err(err) = self.init_pipeline(fd, node_id) {
            tracing::error!("Failed to initialize audio level pipeline: {err}")
        }
    }

    fn init_pipeline(&self, fd: BorrowedFd<'_>, node_id: u32) -> anyhow::Result<()> {
        tracing::debug!("Loading PipeWire audio Node ID: {node_id}");
        let pipeline = gst::Pipeline::new();
        // pipewiresrc's clock stalls it after a stream pause.
        pipeline.use_clock(Some(&gst::SystemClock::obtain()));
        let src = gst::ElementFactory::make("pipewiresrc")
            .property("fd", fd.as_raw_fd())
            .property("path", node_id.to_string())
            .build()?;
        let convert = gst::ElementFactory::make("audioconvert").build()?;
        let level = gst::ElementFactory::make("level")
            .property("interval", 50_000_000u64)
            .property("post-messages", true)
            .build()?;
        let sink = gst::ElementFactory::make("fakesink")
            .property("sync", false)
            .build()?;
        pipeline.add_many([&src, &convert, &level, &sink])?;
        gst::Element::link_many([&src, &convert, &level, &sink])?;

        let level_bar = self.imp().level_bar.downgrade();
        let guard = pipeline.bus().unwrap().add_watch_local(move |_, msg| {
            match msg.view() {
                gst::MessageView::Element(element) => {
                    if let Some(s) = element.structure().filter(|s| s.name() == "level")
                        && let Ok(peaks) = s.get::<&glib::ValueArray>("peak")
                        && let Some(level_bar) = level_bar.upgrade()
                    {
                        // The loudest channel, from MIN_DB..0 dB to 0..1.
                        let peak = peaks
                            .iter()
                            .filter_map(|v| v.get::<f64>().ok())
                            .fold(f64::NEG_INFINITY, f64::max);
                        level_bar.set_value(((peak - MIN_DB) / -MIN_DB).clamp(0.0, 1.0));
                    }
                }
                gst::MessageView::Error(err) => {
                    if let Some(level_bar) = level_bar.upgrade() {
                        level_bar.set_value(0.0);
                    }
                    tracing::error!(
                        "Error from {:?}: {} ({:?})",
                        err.src().map(|s| s.path_string()),
                        err.error(),
                        err.debug()
                    );
                }
                _ => (),
            }
            glib::ControlFlow::Continue
        })?;
        if let Err(err) = pipeline.set_state(gst::State::Playing) {
            let _ = pipeline.set_state(gst::State::Null);
            return Err(err.into());
        }
        self.imp().pipeline.replace(Some(pipeline));
        self.imp().guard.replace(Some(guard));
        Ok(())
    }

    pub fn close_pipeline(&self) {
        if let Some(pipeline) = self.imp().pipeline.take() {
            let _ = pipeline.set_state(gst::State::Null);
        }
        let _ = self.imp().guard.take();
        self.imp().level_bar.set_value(0.0);
    }
}

impl Default for AudioLevel {
    fn default() -> Self {
        glib::Object::new()
    }
}
