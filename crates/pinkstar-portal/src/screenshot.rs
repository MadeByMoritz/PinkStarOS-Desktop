// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Taking the picture for the screenshot portal through the compositor's
//! IPC socket (the same request `pinkstarctl` sends), saved where the
//! Print key saves: `$XDG_PICTURES_DIR/Screenshots`.

use std::path::PathBuf;

/// Where screenshots come from; replaceable for tests.
pub trait ScreenshotSource: Send + Sync + 'static {
    /// Takes a screenshot of the whole screen (the first output) and
    /// returns the PNG file. May block; it runs on its own thread.
    fn take(&self) -> Result<PathBuf, String>;
}

/// Screenshots from the PinkStarOS compositor.
pub struct CompositorScreenshot {
    /// Socket of the compositor.
    pub socket: Option<PathBuf>,
    /// Folder the files go to.
    pub dir: PathBuf,
}

impl CompositorScreenshot {
    /// The compositor of this session and the user's screenshot folder.
    pub fn from_env() -> Self {
        let env = pinkstar_xdg::Env::from_process();
        let base = pinkstar_xdg::BaseDirs::from_env(&env);
        let pictures = pinkstar_xdg::UserDirs::load(&base)
            .get(pinkstar_xdg::UserDir::Pictures)
            .map(PathBuf::from)
            .unwrap_or_else(|| base.home.join("Pictures"));
        Self {
            socket: pinkstar_ipc::socket_path(),
            dir: pictures.join("Screenshots"),
        }
    }
}

impl ScreenshotSource for CompositorScreenshot {
    fn take(&self) -> Result<PathBuf, String> {
        let socket = self.socket.as_ref().ok_or("no compositor socket")?;
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = self.dir.join(format!("pinkstar-{stamp}.png"));
        let mut client = pinkstar_ipc::client::Client::connect(socket)
            .map_err(|e| format!("compositor: {e}"))?;
        let response = client
            .request(&pinkstar_ipc::Request::Screenshot {
                path: path.to_string_lossy().into_owned(),
                output: None,
                presented: false,
            })
            .map_err(|e| format!("compositor: {e}"))?;
        if response.ok {
            Ok(path)
        } else {
            Err(response.error.unwrap_or_else(|| "screenshot failed".into()))
        }
    }
}
