use crate::{Entry, Error, JobStatus, Location, Provider, Remote, Stats, Usage, b64};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// A client of one rclone remote-control server. Cheap to clone; share it between threads.
#[derive(Clone)]
pub struct Rc {
    base: String,
    auth: Option<String>,
    agent: ureq::Agent,
    /// Settings held outside the rclone config (passwords kept in the system keyring), per remote name, as the
    /// connection-string suffix every call on that remote gets: `,pass='…'`. Shared by all clones.
    secrets: Arc<RwLock<HashMap<String, String>>>,
}

/// One setting given to a remote at run time instead of from the config file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Secret {
    /// The option name: `pass`, `key`, `secret_access_key`.
    pub key: String,
    /// The value in clear.
    pub value: String,
    /// rclone reads this option obscured (it is an `IsPassword` option), so it is obscured before use.
    pub password: bool,
}

impl Rc {
    /// A client of the server at `base` (`http://127.0.0.1:5572`), with Basic auth when `user` is given.
    pub fn new(base: impl Into<String>, user: Option<(&str, &str)>) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(3)))
            .timeout_global(Some(Duration::from_secs(300)))
            .build()
            .into();
        let auth = user.map(|(u, p)| format!("Basic {}", b64::encode(format!("{u}:{p}").as_bytes())));
        Self { base: base.into().trim_end_matches('/').to_owned(), auth, agent, secrets: Arc::default() }
    }

    /// Calls `method` (`operations/list`) with `params` and returns rclone's JSON answer.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        let url = format!("{}/{}", self.base, method);
        let mut req = self.agent.post(&url);
        if let Some(a) = &self.auth {
            req = req.header("Authorization", a);
        }
        log::debug!("rc {method} {params}");
        let mut resp = req.send_json(&params).map_err(|e| Error::Transport(e.to_string()))?;
        let status = resp.status().as_u16();
        let body: Value = resp.body_mut().read_json().map_err(|e| Error::Decode(e.to_string()))?;
        if status >= 400 {
            let message = body.get("error").and_then(Value::as_str).unwrap_or("request failed").to_owned();
            return Err(Error::Rclone { status, message });
        }
        Ok(body)
    }

    fn typed<T: serde::de::DeserializeOwned>(&self, method: &str, params: Value, field: Option<&str>) -> Result<T, Error> {
        let mut v = self.call(method, params)?;
        if let Some(f) = field {
            v = v.get_mut(f).map(Value::take).unwrap_or(Value::Null);
        }
        serde_json::from_value(v).map_err(|e| Error::Decode(format!("{method}: {e}")))
    }

    pub fn version(&self) -> Result<String, Error> {
        Ok(self.call("core/version", json!({}))?.get("version").and_then(Value::as_str).unwrap_or("?").to_owned())
    }

    /// The rclone config file the daemon reads and writes.
    pub fn config_path(&self) -> Result<String, Error> {
        let paths = self.call("config/paths", json!({}))?;
        paths.get("config").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| Error::Decode(format!("config/paths: {paths}")))
    }

    pub fn quit(&self) -> Result<(), Error> {
        self.call("core/quit", json!({})).map(drop)
    }

    /// `clear` obscured the way rclone stores passwords (reversible; not encryption).
    pub fn obscure(&self, clear: &str) -> Result<String, Error> {
        let v = self.call("core/obscure", json!({ "clear": clear }))?;
        v.get("obscured").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| Error::Decode("core/obscure: no value".into()))
    }

    // --- secrets kept outside the rclone config ----------------------------------------------------------------

    /// Gives every later call on remote `name` these settings, as if they were in its config. Values are kept in
    /// memory only.
    pub fn set_secrets(&self, name: &str, secrets: &[Secret]) -> Result<(), Error> {
        let mut suffix = String::new();
        for s in secrets.iter().filter(|s| !s.value.is_empty()) {
            let value = if s.password { self.obscure(&s.value)? } else { s.value.clone() };
            suffix.push_str(&format!(",{}='{}'", s.key, value.replace('\'', "''")));
        }
        self.secrets.write().unwrap_or_else(|e| e.into_inner()).insert(name.to_owned(), suffix);
        Ok(())
    }

    pub fn forget_secrets(&self, name: &str) {
        self.secrets.write().unwrap_or_else(|e| e.into_inner()).remove(name);
    }

    pub fn has_secrets(&self, name: &str) -> bool {
        self.secrets.read().unwrap_or_else(|e| e.into_inner()).contains_key(name)
    }

    /// The fs string rclone is given for `fs`: `name,pass='…':` for a remote with secrets, `fs` itself otherwise.
    fn fs(&self, fs: &str) -> String {
        if let Some(name) = fs.strip_suffix(':')
            && let Some(suffix) = self.secrets.read().unwrap_or_else(|e| e.into_inner()).get(name)
            && !suffix.is_empty()
        {
            return format!("{name}{suffix}:");
        }
        fs.to_owned()
    }

    /// `at` as the single fs string the sync calls take, with its remote's secrets.
    fn full(&self, at: &Location) -> String {
        fs_string(&Location { fs: self.fs(&at.fs), path: at.path.clone(), inner: None })
    }

    // --- remotes -----------------------------------------------------------------------------------------------

    /// The configured remotes with their types, sorted by name.
    pub fn remotes(&self) -> Result<Vec<Remote>, Error> {
        let dump = self.call("config/dump", json!({}))?;
        let mut out: Vec<Remote> = dump
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(name, cfg)| Remote { name: name.clone(), kind: cfg.get("type").and_then(Value::as_str).unwrap_or("").to_owned() })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by_key(|r| r.name.to_lowercase());
        Ok(out)
    }

    /// The settings of one remote. Secrets come back obscured, as rclone stores them.
    /// Every remote's settings in rclone.conf, by remote name (`type` among them). Passwords there are as stored:
    /// obscured.
    pub fn config_dump(&self) -> Result<std::collections::BTreeMap<String, serde_json::Map<String, Value>>, Error> {
        let all = self.call("config/dump", json!({}))?;
        let remotes = all.as_object().ok_or_else(|| Error::Decode(format!("config/dump: {all}")))?;
        Ok(remotes.iter().map(|(name, v)| (name.clone(), v.as_object().cloned().unwrap_or_default())).collect())
    }

    pub fn remote_config(&self, name: &str) -> Result<serde_json::Map<String, Value>, Error> {
        Ok(self.call("config/get", json!({ "name": name }))?.as_object().cloned().unwrap_or_default())
    }

    pub fn providers(&self) -> Result<Vec<Provider>, Error> {
        let mut p: Vec<Provider> = self.typed("config/providers", json!({}), Some("providers"))?;
        p.sort_by_key(|x| x.description.to_lowercase());
        Ok(p)
    }

    /// Creates remote `name` of back end `kind`. Passwords are given in clear and obscured by rclone. Never asks
    /// interactive questions (OAuth back ends need `rclone config` or a token parameter). Questions rclone still has
    /// after the parameters (whether to refresh a token given, which OneDrive drive) take their default answers, as
    /// Enter does in `rclone config`; one without a default is an error with its text.
    pub fn create_remote(&self, name: &str, kind: &str, parameters: serde_json::Map<String, Value>) -> Result<(), Error> {
        let params = json!({ "name": name, "type": kind, "parameters": parameters, "opt": { "obscure": true, "nonInteractive": true } });
        let mut answer = self.call("config/create", params)?;
        for _ in 0..MAX_QUESTIONS {
            let Some((state, result)) = next_answer(&answer)? else { return Ok(()) };
            let params = json!({ "name": name, "parameters": {}, "opt": { "obscure": true, "nonInteractive": true, "continue": true, "state": state, "result": result } });
            answer = self.call("config/update", params)?;
        }
        Err(Error::Rclone { status: 0, message: format!("rclone kept asking questions while making “{name}”") })
    }

    pub fn update_remote(&self, name: &str, parameters: serde_json::Map<String, Value>) -> Result<(), Error> {
        let params = json!({ "name": name, "parameters": parameters, "opt": { "obscure": true, "nonInteractive": true } });
        self.call("config/update", params).map(drop)
    }

    pub fn delete_remote(&self, name: &str) -> Result<(), Error> {
        self.call("config/delete", json!({ "name": name })).map(drop)
    }

    // --- browsing ----------------------------------------------------------------------------------------------

    /// The entries directly in `at`.
    /// Every file anywhere under the folder `at`, its path relative to `at`: one walk, without times or types.
    pub fn list_files_under(&self, at: &Location) -> Result<Vec<Entry>, Error> {
        let opt = json!({ "recurse": true, "filesOnly": true, "noModTime": true, "noMimeType": true });
        self.typed("operations/list", json!({ "fs": self.full(at), "remote": "", "opt": opt }), Some("list"))
    }

    /// Everything under the folder `at`, at any depth, that the filter rule `rule` (`*report*`) keeps, case ignored,
    /// its path relative to `at`. The folders walked through come too: a rule keeps every folder it may look in.
    pub fn find_under(&self, at: &Location, rule: &str) -> Result<Vec<Entry>, Error> {
        let opt = json!({ "recurse": true, "noMimeType": true });
        let filter = json!({ "IncludeRule": [rule], "IgnoreCase": true });
        self.typed("operations/list", json!({ "fs": self.full(at), "remote": "", "opt": opt, "_filter": filter }), Some("list"))
    }

    pub fn list(&self, at: &Location) -> Result<Vec<Entry>, Error> {
        self.typed("operations/list", json!({ "fs": self.fs(&at.fs), "remote": at.path }), Some("list"))
    }

    /// Space on the remote, where the back end reports it.
    pub fn about(&self, fs: &str) -> Result<Usage, Error> {
        self.typed("operations/about", json!({ "fs": self.fs(fs) }), None)
    }

    /// The entry `at` names (a file or a folder), `None` when there is none.
    pub fn stat(&self, at: &Location) -> Result<Option<Entry>, Error> {
        self.typed("operations/stat", json!({ "fs": self.fs(&at.fs), "remote": at.path }), Some("item"))
    }

    /// How many files are in the folder `at`, everything below it included, and their total size in bytes.
    pub fn size(&self, at: &Location) -> Result<(i64, i64), Error> {
        let v = self.call("operations/size", json!({ "fs": self.full(at) }))?;
        let num = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
        Ok((num("count"), num("bytes")))
    }

    pub fn mkdir(&self, at: &Location) -> Result<(), Error> {
        self.call("operations/mkdir", json!({ "fs": self.fs(&at.fs), "remote": at.path })).map(drop)
    }

    /// Removes an empty folder.
    pub fn rmdir(&self, at: &Location) -> Result<(), Error> {
        self.call("operations/rmdir", json!({ "fs": self.fs(&at.fs), "remote": at.path })).map(drop)
    }

    pub fn delete_file(&self, at: &Location) -> Result<(), Error> {
        self.call("operations/deletefile", json!({ "fs": self.fs(&at.fs), "remote": at.path })).map(drop)
    }

    /// Deletes a directory and everything in it.
    pub fn purge(&self, at: &Location) -> Result<(), Error> {
        self.call("operations/purge", json!({ "fs": self.fs(&at.fs), "remote": at.path })).map(drop)
    }

    /// A public link to the file or directory, where the back end supports one.
    pub fn public_link(&self, at: &Location) -> Result<String, Error> {
        Ok(self.call("operations/publiclink", json!({ "fs": self.fs(&at.fs), "remote": at.path }))?.get("url").and_then(Value::as_str).unwrap_or("").to_owned())
    }

    // --- transfers (asynchronous jobs) -------------------------------------------------------------------------

    fn job(&self, method: &str, mut params: Value) -> Result<i64, Error> {
        params["_async"] = json!(true);
        self.call(method, params)?.get("jobid").and_then(Value::as_i64).ok_or_else(|| Error::Decode(format!("{method}: no jobid")))
    }

    /// Starts copying (or moving) one file; returns the job id.
    pub fn start_file(&self, from: &Location, to: &Location, mv: bool) -> Result<i64, Error> {
        let method = if mv { "operations/movefile" } else { "operations/copyfile" };
        self.job(method, json!({ "srcFs": self.fs(&from.fs), "srcRemote": from.path, "dstFs": self.fs(&to.fs), "dstRemote": to.path }))
    }

    /// Starts copying (or moving) a directory tree into `to`; returns the job id.
    pub fn start_dir(&self, from: &Location, to: &Location, mv: bool) -> Result<i64, Error> {
        let (src, dst) = (self.full(from), self.full(to));
        // sync/* creates empty folders inside the source but not the destination itself.
        self.mkdir(to)?;
        if mv {
            self.job("sync/move", json!({ "srcFs": src, "dstFs": dst, "createEmptySrcDirs": true, "deleteEmptySrcDirs": true }))
        } else {
            self.job("sync/copy", json!({ "srcFs": src, "dstFs": dst, "createEmptySrcDirs": true }))
        }
    }

    /// Starts comparing the folder `from` with `to` (sizes and checksums): what a sync of `from` onto `to` would
    /// change. The answer is the finished job's output ([`job_output`](Self::job_output), [`SyncPlan::from_check`]).
    pub fn start_check(&self, from: &Location, to: &Location) -> Result<i64, Error> {
        self.job("operations/check", json!({ "srcFs": self.full(from), "dstFs": self.full(to), "combined": true }))
    }

    /// Starts making the folder `to` the same as `from`: copies what is new or changed, deletes what `from` does not
    /// have. Returns the job id.
    pub fn start_sync(&self, from: &Location, to: &Location) -> Result<i64, Error> {
        let (src, dst) = (self.full(from), self.full(to));
        self.mkdir(to)?;
        self.job("sync/sync", json!({ "srcFs": src, "dstFs": dst, "createEmptySrcDirs": true }))
    }

    /// What a finished job returned.
    pub fn job_output(&self, id: i64) -> Result<Value, Error> {
        Ok(self.call("job/status", json!({ "jobid": id }))?.get("output").cloned().unwrap_or(Value::Null))
    }

    pub fn job_status(&self, id: i64) -> Result<JobStatus, Error> {
        self.typed("job/status", json!({ "jobid": id }), None)
    }

    pub fn stop_job(&self, id: i64) -> Result<(), Error> {
        self.call("job/stop", json!({ "jobid": id })).map(drop)
    }

    /// Transfer statistics of one job (`Some(id)`) or of everything.
    pub fn stats(&self, job: Option<i64>) -> Result<Stats, Error> {
        let params = match job {
            Some(id) => json!({ "group": format!("job/{id}") }),
            None => json!({}),
        };
        self.typed("core/stats", params, None)
    }
}

/// `fs` and `path` as the single fs string the sync calls take: `remote:path`, `/abs/path`.
fn fs_string(l: &Location) -> String {
    if l.is_local() {
        let sep = if l.fs.ends_with('/') || l.fs.ends_with('\\') { "" } else { "/" };
        format!("{}{}{}", l.fs, sep, l.path)
    } else {
        format!("{}{}", l.fs, l.path)
    }
}

/// The most questions `create_remote` answers for one remote.
const MAX_QUESTIONS: usize = 20;

/// The next question in a `config/create` or continued `config/update` answer, with its default answer: `None` when
/// rclone asks nothing more. A question with no default (its answer must be typed) is an error with its text.
fn next_answer(answer: &Value) -> Result<Option<(String, String)>, Error> {
    let state = answer.get("State").and_then(Value::as_str).unwrap_or_default();
    if state.is_empty() {
        return Ok(None);
    }
    let Some(option) = answer.get("Option").filter(|o| !o.is_null()) else { return Ok(Some((state.to_owned(), String::new()))) };
    let default = option.get("DefaultStr").and_then(Value::as_str).unwrap_or_default();
    let value = option.get("ValueStr").and_then(Value::as_str).unwrap_or_default();
    let required = option.get("Required").and_then(Value::as_bool).unwrap_or(false);
    // The token was just given: never sign in a second time (Google Drive's default is to).
    if option.get("Name").and_then(Value::as_str) == Some("config_refresh_token") {
        return Ok(Some((state.to_owned(), "false".to_owned())));
    }
    let result = if value.is_empty() { default } else { value };
    if result.is_empty() && required {
        let help = option.get("Help").and_then(Value::as_str).unwrap_or_default().lines().next().unwrap_or("a setting").trim().to_owned();
        return Err(Error::Rclone { status: 0, message: format!("rclone needs an answer Cyberdog cannot give: {help} Run “rclone config” to finish this connection.") });
    }
    Ok(Some((state.to_owned(), result.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rclones_remaining_questions_take_their_defaults() {
        assert!(next_answer(&json!({ "State": "", "Option": null })).unwrap().is_none(), "done");
        assert!(next_answer(&json!({})).unwrap().is_none());
        let refresh = json!({ "State": "*oauth-confirm,,,", "Option": { "Name": "config_refresh_token", "DefaultStr": "false", "ValueStr": "false" } });
        assert_eq!(next_answer(&refresh).unwrap(), Some(("*oauth-confirm,,,".to_owned(), "false".to_owned())));
        let drive_refresh = json!({ "State": "*oauth-confirm,teamdrive,oauth,", "Option": { "Name": "config_refresh_token", "DefaultStr": "true", "ValueStr": "true" } });
        assert_eq!(next_answer(&drive_refresh).unwrap().map(|a| a.1).as_deref(), Some("false"), "never a second sign-in");
        let drive_type = json!({ "State": "choose_type_done", "Option": { "Name": "config_driveid", "DefaultStr": "", "ValueStr": "abc123" } });
        assert_eq!(next_answer(&drive_type).unwrap(), Some(("choose_type_done".to_owned(), "abc123".to_owned())), "the value rclone proposes");
        let typed = json!({ "State": "x", "Option": { "Name": "config_code", "Help": "Enter the code.\nMore.", "Required": true, "DefaultStr": "" } });
        assert!(matches!(next_answer(&typed), Err(Error::Rclone { message, .. }) if message.contains("Enter the code.")));
    }

    #[test]
    fn fs_strings() {
        assert_eq!(fs_string(&Location::new("/", "home/me")), "/home/me");
        assert_eq!(fs_string(&Location::new("/", "")), "/");
        assert_eq!(fs_string(&Location::new("s3:", "b/k")), "s3:b/k");
    }

    #[test]
    fn secrets_go_in_the_fs_string() {
        let rc = Rc::new("http://127.0.0.1:1", None);
        rc.set_secrets("b2", &[Secret { key: "key".into(), value: "a'b,c:d".into(), password: false }]).unwrap();
        assert_eq!(rc.fs("b2:"), "b2,key='a''b,c:d':");
        assert_eq!(rc.full(&Location::new("b2:", "bucket/x")), "b2,key='a''b,c:d':bucket/x");
        assert_eq!(rc.fs("other:"), "other:");
        assert_eq!(rc.fs("/"), "/");
        rc.forget_secrets("b2");
        assert_eq!(rc.fs("b2:"), "b2:");
    }
}
