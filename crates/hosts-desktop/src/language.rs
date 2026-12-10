use std::{
    fs,
    io::{self, Write as _},
    path::Path,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Language {
    English,
    #[default]
    Chinese,
}

impl Language {
    pub(crate) fn text(self, english: &'static str, chinese: &'static str) -> &'static str {
        match self {
            Self::English => english,
            Self::Chinese => chinese,
        }
    }

    pub(crate) fn tag(self) -> &'static str {
        self.text("en", "zh-CN")
    }

    pub(crate) fn set_name<'a>(self, id: &str, name: &'a str) -> &'a str {
        if id == "local" && name == hosts_core::DEFAULT_RECORD_SET_NAME {
            self.text("Local configuration", hosts_core::DEFAULT_RECORD_SET_NAME)
        } else {
            name
        }
    }

    pub(crate) fn filter_hint(self) -> &'static str {
        self.text("Filter by IP or hostname", "筛选 IP 或主机名")
    }

    pub(crate) fn load(path: &Path) -> Self {
        match fs::read_to_string(path).as_deref().map(str::trim) {
            Ok("en") => Self::English,
            _ => Self::Chinese,
        }
    }

    pub(crate) fn save(self, path: &Path) -> io::Result<()> {
        // Keep the old choice if the write fails. Each app process has one UI thread.
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&temporary)?;
        let result = file
            .write_all(self.tag().as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        let result = result.and_then(|()| fs::rename(&temporary, path));
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

impl gpui_kit::component::select::SelectItem for Language {
    type Value = Self;

    fn title(&self) -> gpui_kit::SharedString {
        self.text("English", "中文").into()
    }

    fn value(&self) -> &Self {
        self
    }
}
