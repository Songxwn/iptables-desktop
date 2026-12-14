use std::process::{Command, Stdio};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Direct,
    Proxy,
    JumpServer,
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct Connection {
    pub mode: Mode,
    pub host: String,
    pub user: String,
    pub port: String,
    pub proxy: String,
    pub login: String,
}

pub struct Request {
    args: Vec<String>,
    command: String,
}

impl Connection {
    pub fn request(&self, script: String) -> Result<Request, String> {
        let valid = |s: &str, extra: &str| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c) || extra.contains(c))
        };
        let user = if self.mode == Mode::JumpServer {
            &self.login
        } else {
            &self.user
        };
        if !valid(&self.host, ":") || !valid(user, "@:+") {
            return Err("请检查主机名和 SSH 登录名".into());
        }
        if self.port.parse::<u16>().unwrap_or(0) == 0 {
            return Err("端口应为 1–65535".into());
        }
        let mut args: Vec<String> = [
            "-T",
            "-n",
            "-oBatchMode=yes",
            "-oStrictHostKeyChecking=yes",
            "-oConnectTimeout=12",
            "-oServerAliveInterval=10",
            "-oServerAliveCountMax=2",
            "-p",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        args.push(self.port.clone());
        if self.mode == Mode::Proxy {
            if !valid(&self.proxy, "@:[]") {
                return Err("请填写跳板，例如 admin@bastion:22".into());
            }
            args.extend(["-J".into(), self.proxy.clone()]);
        }
        args.extend(["-l".into(), user.clone(), self.host.clone()]);
        // A single privilege boundary covers pipelines, redirections and shell builtins too.
        let script = format!("export PATH=/usr/sbin:/usr/bin:/sbin:/bin\n{script}");
        let command = format!("sudo -n /bin/sh -ec {}", shell_words::quote(&script));
        Ok(Request { args, command })
    }
}

impl Request {
    pub fn command(&self) -> &str {
        &self.command
    }

    pub fn preview(&self, heading: &str) -> String {
        format!("ssh {}\n\n{heading}\n{}", self.args.join(" "), self.command)
    }

    pub fn run(self) -> Result<(String, String), String> {
        let mut ssh = Command::new("ssh");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            ssh.creation_flags(0x08000000);
        }
        let out = ssh
            .args(self.args)
            .arg(self.command)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("无法运行 OpenSSH：{e}"))?;
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8(out.stdout).map_err(|_| "远端输出不是 UTF-8")?;
        if !out.status.success() {
            return Err(format!(
                "SSH / 远端命令失败 ({})\n{stderr}\n{stdout}",
                out.status
            ));
        }
        Ok((stdout, stderr))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::rules::{self, Rule, System};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn remote_scripts_under_bash_and_dash() {
        let conn = Connection {
            host: "example.org".into(),
            user: "test".into(),
            port: "22".into(),
            ..Default::default()
        };
        let root = std::env::temp_dir().join(format!("nat-desk-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let dir = root.to_str().unwrap();
        let save_mock = root.join("iptables-save");
        fs::write(
            &save_mock,
            "#!/bin/sh\necho '*nat'\necho COMMIT\nexit \"$FAIL\"\n",
        )
        .unwrap();
        fs::set_permissions(&save_mock, fs::Permissions::from_mode(0o700)).unwrap();
        for (shell, release, system) in [
            ("bash", "ID=\"centos\"\nVERSION_ID=\"7\"", System::CentOS),
            ("dash", "ID=debian\nVERSION_ID=\"11\"", System::Debian),
        ] {
            fs::write(root.join("os-release"), release).unwrap();
            // Replace the privileged programs and filesystem with isolated fixtures.
            let run = |body: String, fail: bool| {
                let req = conn.request(body).unwrap();
                let args = shell_words::split(req.command()).unwrap();
                assert_eq!(&args[..4], &["sudo", "-n", "/bin/sh", "-ec"]);
                assert_eq!(args.len(), 5);
                let script = args[4]
                    .replace("/etc/", &format!("{dir}/"))
                    .replace("export PATH=", &format!("export PATH={dir}:"));
                let mock = r#"iptables() {
                    if [ "$*" = '-t nat -S' ]; then echo '-P POSTROUTING ACCEPT'; else printf '%s\n' "$@"; fi
                }"#;
                Command::new(shell)
                    .args(["-ec", &format!("{mock}\n{script}")])
                    .env("FAIL", if fail { "1" } else { "0" })
                    .output()
                    .unwrap()
            };
            let result = run(rules::read("nat"), false);
            assert!(result.status.success(), "{result:?}");
            let text = String::from_utf8(result.stdout).unwrap();
            let (detected, snapshot) = rules::split_read(&text).unwrap();
            assert_eq!(detected, Some(system));
            let mut rule = Rule::new("SNAT");
            rule.to = "192.0.2.42".into();
            rule.comment = "LAN 'network' $HOME".into();
            for (number, delete, op) in [(0, false, "-A"), (1, false, "-R"), (1, true, "-D")] {
                rule.number = number;
                let action = rule.action("nat", delete).unwrap();
                let out = run(rules::guarded("nat", snapshot, &action), false);
                assert!(out.status.success(), "{out:?}");
                let args = String::from_utf8(out.stdout).unwrap();
                assert!(args.lines().any(|a| a == op));
                if !delete {
                    assert!(args.contains(&rule.comment));
                }
                assert!(!run(rules::guarded("nat", "stale", &action), false)
                    .status
                    .success());
            }
            let file = root.join(system.path().trim_start_matches("/etc/"));
            let saved = run(system.save(), false);
            assert!(saved.status.success(), "{saved:?}");
            assert_eq!(fs::read_to_string(&file).unwrap(), "*nat\nCOMMIT\n");
            fs::write(&file, "original").unwrap();
            assert!(!run(system.save(), true).status.success());
            assert_eq!(fs::read_to_string(&file).unwrap(), "original");
        }
        fs::remove_dir_all(root).unwrap();
    }
}
