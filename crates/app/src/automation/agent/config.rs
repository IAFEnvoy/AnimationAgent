use super::*;
use std::{fs, path::PathBuf};

#[derive(Clone, serde::Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub base: String,
    pub model: String,
    pub key: String,
    pub system: String,
    pub limit: usize,
    pub threshold: usize,
    pub compact: bool,
    pub ai_compact: bool,
    pub compact_target: usize,
    pub keep_rounds: usize,
    pub summary_model: String,
    pub rule_fallback: bool,
    pub thinking: bool,
    pub vision_enabled: bool,
    pub vision_base: String,
    pub vision_key: String,
    pub vision_model: String,
    pub task_tokens: u64,
    pub task_cost: f64,
    pub input_price: f64,
    pub output_price: f64,
    pub vision_input_price: f64,
    pub vision_output_price: f64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            base: "https://api.deepseek.com".into(),
            model: "deepseek-flash".into(),
            key: String::new(),
            system: String::new(),
            limit: 262144,
            threshold: 60,
            ai_compact: true,
            compact_target: 30,
            keep_rounds: 2,
            summary_model: String::new(),
            rule_fallback: true,
            compact: true,
            thinking: true,
            vision_enabled: false,
            vision_base: String::new(),
            vision_key: String::new(),
            vision_model: String::new(),
            task_tokens: 0,
            task_cost: 0.,
            input_price: 0.,
            output_price: 0.,
            vision_input_price: 0.,
            vision_output_price: 0.,
        }
    }
}
#[cfg(windows)]
pub(crate) fn protect(bytes: &mut [u8], save: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // DPAPI owns the output buffer until LocalFree. No machine-wide flag.
    unsafe {
        let ok = if save {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        ensure!(!out.pbData.is_null(), "配置数据为空");
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}
#[cfg(not(windows))]
pub(crate) fn protect(_: &mut [u8], _: bool) -> Result<Vec<u8>> {
    bail!("本地配置需要 Windows DPAPI")
}
impl Config {
    fn path() -> Result<PathBuf> {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("缺少 LOCALAPPDATA")?)
                .join("AnimationAgent/ai.bin"),
        )
    }
    pub fn load() -> Result<Self> {
        #[cfg(not(windows))]
        return Ok(Self::default());
        #[cfg(windows)]
        Self::read(&Self::path()?)
    }
    #[cfg(windows)]
    fn read(file: &Path) -> Result<Self> {
        match fs::read(file) {
            Ok(mut data) => Ok(serde_json::from_slice(&protect(&mut data, false)?)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save(&mut self) -> Result<()> {
        self.write(&Self::path()?)
    }
    fn write(&mut self, file: &Path) -> Result<()> {
        self.base = self.base.trim().trim_end_matches('/').to_string();
        self.key = self.key.trim().into();
        self.model = self.model.trim().into();
        self.endpoint()?;
        self.vision_base = self.vision_base.trim().trim_end_matches('/').into();
        self.vision_model = self.vision_model.trim().into();
        self.vision_key = self.vision_key.trim().into();
        if self.vision_enabled {
            self.vision_endpoint()?;
        }
        self.validate_budget()?;
        let dir = file.parent().unwrap();
        fs::create_dir_all(dir)?;
        let tmp = tempfile::NamedTempFile::new_in(dir)?;
        fs::write(tmp.path(), protect(&mut serde_json::to_vec(self)?, true)?)?;
        tmp.persist(file)?;
        Ok(())
    }
    pub fn vision_endpoint(&self) -> Result<reqwest::Url> {
        ensure!(self.vision_enabled, "未启用视觉模型");
        let model = Self {
            base: self.vision_base.clone(),
            model: self.vision_model.clone(),
            ..Default::default()
        };
        let url = model.endpoint()?;
        ensure!(
            url.scheme() == "http" || !self.vision_key.is_empty(),
            "请填写独立视觉 API Key"
        );
        Ok(url)
    }
    pub fn validate_budget(&self) -> Result<()> {
        ensure!(
            [
                self.task_cost,
                self.input_price,
                self.output_price,
                self.vision_input_price,
                self.vision_output_price
            ]
            .into_iter()
            .all(|x| x.is_finite() && x >= 0.),
            "预算和价格必须是非负数"
        );
        if self.task_cost > 0. {
            ensure!(
                self.input_price > 0. && self.output_price > 0.,
                "启用费用限制需填写输入、输出单价"
            );
            ensure!(
                !self.vision_enabled
                    || (self.vision_input_price > 0. && self.vision_output_price > 0.),
                "请填写独立视觉单价"
            );
        }
        Ok(())
    }
    pub fn endpoint(&self) -> Result<reqwest::Url> {
        ensure!(!self.model.trim().is_empty(), "请填写模型名");
        ensure!(
            (2000..=10_000_000).contains(&self.limit)
                && (30..=95).contains(&self.threshold)
                && (1..=8).contains(&self.keep_rounds)
                && (10..=90).contains(&self.compact_target),
            "上下文或压缩阈值无效"
        );
        let mut url = reqwest::Url::parse(self.base.trim())?;
        ensure!(
            url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "Base URL 不应含凭据、查询或片段"
        );
        ensure!(
            url.scheme() == "https"
                || (url.scheme() == "http"
                    && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))),
            "请使用 HTTPS 或本机 HTTP 地址"
        );
        let path = url.path().trim_end_matches('/');
        let path = if path.ends_with("/chat/completions") {
            path.to_owned()
        } else {
            format!("{path}/chat/completions")
        };
        url.set_path(&path);
        Ok(url)
    }
    pub fn official(&self) -> bool {
        self.endpoint()
            .is_ok_and(|u| u.origin().ascii_serialization() == "https://api.deepseek.com")
    }
    pub fn token(&self) -> Result<String> {
        if self.key.is_empty() && self.official() {
            return std::env::var("DEEPSEEK_API_KEY")
                .ok()
                .filter(|k| !k.trim().is_empty())
                .context("请在 AI 设置填写密钥或配置 DEEPSEEK_API_KEY");
        }
        Ok(self.key.clone())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_isolation() -> Result<()> {
        let mut c = Config::default();
        assert!(c.official());
        c.base = "https://api.deepseek.com.example.org/v1/".into();
        assert_eq!(c.token()?, "");
        assert_eq!(
            c.endpoint()?.as_str(),
            "https://api.deepseek.com.example.org/v1/chat/completions"
        );
        c.base = "https://api.deepseek.com:8443".into();
        assert!(!c.official());
        c.base = "http://remote.test".into();
        assert!(c.endpoint().is_err());
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    fn private_config_roundtrip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("ai.bin");
        let mut cfg = Config {
            key: "mock token".into(),
            model: "test-model".into(),
            system: "测试".into(),
            ..Config::default()
        };
        cfg.write(&path)?;
        cfg.threshold = 55;
        cfg.write(&path)?;
        let loaded = Config::read(&path)?;
        assert_eq!(loaded.model, "test-model");
        assert_eq!(loaded.threshold, 55);
        assert_eq!(loaded.system, "测试");
        assert_eq!(loaded.key, "mock token");
        let mut data = b"mock token".to_vec();
        let mut sealed = protect(&mut data, true)?;
        assert_ne!(sealed, data);
        assert_eq!(protect(&mut sealed, false)?, data);
        Ok(())
    }
}
