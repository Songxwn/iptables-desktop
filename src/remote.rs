use std::process::{Command, Stdio};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    #[default]
    Direct,
    Proxy,
    JumpServer,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Auth {
    #[default]
    Agent,
    Password,
    Key,
}

#[derive(Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Connection {
    pub mode: Mode,
    pub host: String,
    pub user: String,
    pub port: String,
    pub proxy: String,
    /// Legacy direct asset login saved by v0.13 and earlier; migrated to asset/account.
    pub login: String,
    pub auth: Auth,
    pub key: String,
    /// JumpServer terminal flow: asset address/name searched in the Opt> menu.
    #[serde(default)]
    pub asset: String,
    /// Optional asset name saved from the asset browser to disambiguate a shared address.
    #[serde(default)]
    pub asset_name: String,
    /// Optional asset account username/name selected in the Account> menu.
    #[serde(default)]
    pub account: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct JumpTarget {
    pub asset: String,
    pub asset_name: String,
    pub account: String,
}

pub struct Request {
    args: Vec<String>,
    command: String,
    script: String,
    interactive: bool,
    jumpserver: bool,
    jump_target: Option<JumpTarget>,
}

impl Connection {
    pub fn request(&self, script: String) -> Result<Request, String> {
        let valid = |s: &str, extra: &str| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c) || extra.contains(c))
        };
        let js = self.mode == Mode::JumpServer;
        if !valid(&self.host, ":") {
            return Err("请检查主机名和 SSH 登录名".into());
        }
        if js {
            // Never let the gateway username contain direct-login separators.
            let ok = !self.user.is_empty()
                && !self.user.starts_with('-')
                && self
                    .user
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c));
            if !ok {
                return Err("请检查 JumpServer 用户名（不能包含 @ 或 #）".into());
            }
        } else if !valid(&self.user, "@:+") {
            return Err("请检查主机名和 SSH 登录名".into());
        }
        if self.port.parse::<u16>().unwrap_or(0) == 0 {
            return Err("端口应为 1–65535".into());
        }
        let jump_target = if js {
            let asset = self.asset.trim().trim_start_matches('/').trim();
            if asset.is_empty() {
                return Err("请填写要在 JumpServer 终端选择的资产（地址或名称）".into());
            }
            if asset.chars().any(char::is_control)
                || self.asset_name.chars().any(char::is_control)
                || self.account.chars().any(char::is_control)
            {
                return Err("资产或账号不能包含控制字符".into());
            }
            Some(JumpTarget {
                asset: asset.to_owned(),
                asset_name: self.asset_name.trim().to_owned(),
                account: self.account.trim().to_owned(),
            })
        } else {
            None
        };
        let mut args: Vec<String> = Vec::new();
        if js {
            // JumpServer's interactive Opt> menu needs a remote PTY and no stdin redirect.
            args.push("-tt".into());
        } else {
            args.extend(["-T".into(), "-n".into()]);
        }
        args.extend(
            [
                "-oStrictHostKeyChecking=yes",
                "-oConnectTimeout=12",
                "-oServerAliveInterval=10",
                "-oServerAliveCountMax=2",
                // Disable the local ~ escape filter; menu input and scripts must go through verbatim.
                "-e",
                "none",
                "-p",
            ]
            .into_iter()
            .map(String::from),
        );
        args.push(self.port.clone());
        match self.auth {
            Auth::Agent => args.push("-oBatchMode=yes".into()),
            Auth::Password => args.extend([
                "-oBatchMode=no".into(),
                // Prefer keyboard-interactive so JumpServer password + OTP rounds stay in askpass.
                "-oPreferredAuthentications=keyboard-interactive,password".into(),
                "-oPasswordAuthentication=yes".into(),
                // The older alias is still accepted by current OpenSSH and works on 8.4-8.6 too.
                "-oChallengeResponseAuthentication=yes".into(),
                "-oPubkeyAuthentication=no".into(),
                "-oNumberOfPasswordPrompts=3".into(),
            ]),
            Auth::Key => {
                let file = std::path::Path::new(&self.key);
                if !file.is_absolute()
                    || !file.is_file()
                    || self.key.chars().any(char::is_control)
                    || self.key.to_ascii_lowercase().ends_with(".pub")
                {
                    return Err("请选择有效的私钥文件（绝对路径）".into());
                }
                // JumpServer may require an OTP/login confirmation after the key.
                let preferred = if js {
                    "publickey,keyboard-interactive"
                } else {
                    "publickey"
                };
                args.extend([
                    "-oBatchMode=no".into(),
                    format!("-oPreferredAuthentications={preferred}"),
                    "-oPubkeyAuthentication=yes".into(),
                    "-oIdentitiesOnly=yes".into(),
                    "-oIdentityAgent=none".into(),
                    "-i".into(),
                    self.key.clone(),
                ]);
            }
        }
        if self.auth != Auth::Agent {
            args.extend(["-oControlMaster=no".into(), "-oControlPath=none".into()]);
        }
        if self.mode == Mode::Proxy {
            if !valid(&self.proxy, "@:[]") {
                return Err("请填写跳板，例如 admin@bastion:22".into());
            }
            args.extend(["-J".into(), self.proxy.clone()]);
        }
        args.extend(["-l".into(), self.user.clone(), self.host.clone()]);
        // A single privilege boundary covers pipelines, redirections and shell builtins too.
        let script = format!("export PATH=/usr/sbin:/usr/bin:/sbin:/bin\n{script}");
        let command = format!("sudo -n /bin/sh -ec {}", shell_words::quote(&script));
        Ok(Request {
            args,
            command,
            script,
            interactive: self.auth != Auth::Agent,
            jumpserver: js,
            jump_target,
        })
    }
}

impl Request {
    pub fn command(&self) -> &str {
        &self.command
    }

    pub fn preview(&self) -> String {
        // Confirmation shows only the commands that touch iptables.
        let lines: Vec<&str> = self
            .script
            .lines()
            .filter(|line| line.trim_start().starts_with("iptables"))
            .collect();
        if lines.is_empty() {
            self.script.clone()
        } else {
            lines.join("\n")
        }
    }

    pub fn full_preview(&self) -> &str {
        &self.script
    }

    pub fn run(self, password: zeroize::Zeroizing<String>) -> Result<std::process::Output, String> {
        let Request {
            args,
            command,
            interactive,
            jumpserver,
            jump_target,
            ..
        } = self;
        let mut ssh = Command::new("ssh");
        ssh.env_remove("NAT_DESK_CHANNEL")
            .env_remove("NAT_DESK_PROXY")
            .env_remove("NAT_DESK_TARGET")
            .env_remove("NAT_DESK_JUMPSERVER");
        if jumpserver {
            ssh.env("NAT_DESK_JUMPSERVER", "1");
        }
        let _delivery = if !password.is_empty() && interactive {
            if args.iter().any(|a| a == "-J") {
                ssh.env("NAT_DESK_PROXY", "1");
            }
            let n = args.len();
            ssh.env(
                "NAT_DESK_TARGET",
                format!("{}@{}", args[n - 2], args[n - 1]),
            );
            Some(
                crate::askpass::offer(&mut ssh, password)
                    .map_err(|e| format!("无法运行 OpenSSH：{e}"))?,
            )
        } else {
            None
        };
        if interactive {
            let exe = std::env::current_exe().map_err(|e| format!("无法运行 OpenSSH：{e}"))?;
            ssh.env("SSH_ASKPASS", exe)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("NAT_DESK_ASKPASS", "1")
                .env_remove("SSH_ASKPASS_PROMPT");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            ssh.creation_flags(0x08000000);
        }
        ssh.args(args);
        if let Some(target) = jump_target {
            // No remote command: KoKo starts the interactive menu and then proxies the shell.
            return crate::jumpserver::run(ssh, &command, &target);
        }
        ssh.arg(command)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("无法运行 OpenSSH：{e}"))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::rules::{self, Rule, System};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn explicit_auth_is_separate_from_remote_script() {
        for mode in [Mode::Direct, Mode::JumpServer, Mode::Proxy] {
            let mut c = Connection {
                mode,
                host: "example.org".into(),
                port: "2222".into(),
                user: "ops".into(),
                proxy: "user@jump".into(),
                asset: "10.0.0.5".into(),
                account: "root".into(),
                ..Default::default()
            };
            let script = rules::read("nat");
            let original = c.request(script.clone()).unwrap();
            assert!(!original.interactive);
            c.auth = Auth::Password;
            let password = c.request(script.clone()).unwrap();
            assert!(password.interactive);
            assert!(password
                .args
                .iter()
                .any(|s| s == "-oPubkeyAuthentication=no"));
            assert_eq!(original.command(), password.command());
            c.auth = Auth::Key;
            assert!(c.request(script.clone()).is_err());
            c.key = std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let key = c.request(script).unwrap();
            assert!(key
                .args
                .windows(2)
                .any(|pair| pair[0] == "-i" && pair[1] == c.key));
            assert_eq!(key.command(), original.command());
            // Confirmation shows only what runs on the server, never local ssh options.
            assert!(original.preview().contains("iptables -t nat -S"));
            assert!(!original.preview().contains("os="));
            assert!(!original.preview().contains("ssh "));
            assert!(original.full_preview().contains("os="));
            assert!(original.full_preview().contains("iptables -t nat -S"));
        }
    }

    #[test]
    fn jumpserver_terminal_uses_menu_target_and_custom_port() {
        let conn = Connection {
            mode: Mode::JumpServer,
            host: "jms.example.com".into(),
            port: "2202".into(),
            user: "alice".into(),
            asset: "/10.0.0.5".into(),
            asset_name: "db".into(),
            account: "root".into(),
            auth: Auth::Password,
            ..Default::default()
        };
        let req = conn.request(rules::read("nat")).unwrap();
        assert!(req.interactive && req.jumpserver);
        assert_eq!(
            req.jump_target,
            Some(JumpTarget {
                asset: "10.0.0.5".into(),
                asset_name: "db".into(),
                account: "root".into(),
            })
        );
        // The standard SSH terminal flow needs a PTY, no stdin redirect and no remote command.
        assert!(req.args.iter().any(|arg| arg == "-tt"));
        assert!(!req.args.iter().any(|arg| arg == "-T" || arg == "-n"));
        assert!(req
            .args
            .windows(2)
            .any(|pair| pair[0] == "-p" && pair[1] == "2202"));
        assert!(req
            .args
            .windows(2)
            .any(|pair| pair[0] == "-l" && pair[1] == "alice"));
        for option in [
            "-oBatchMode=no",
            "-oPreferredAuthentications=keyboard-interactive,password",
            "-oChallengeResponseAuthentication=yes",
            "-oPubkeyAuthentication=no",
            "-oNumberOfPasswordPrompts=3",
        ] {
            assert!(req.args.iter().any(|arg| arg == option), "{option}");
        }
        // The menu handles direct-login separators itself, so never put them in the username.
        let direct = Connection {
            user: "alice@ops@10.0.0.5".into(),
            ..conn.clone()
        };
        assert!(direct.request(rules::read("nat")).is_err());
        let no_asset = Connection {
            asset: " ".into(),
            ..conn.clone()
        };
        assert!(no_asset.request(rules::read("nat")).is_err());
        // An invalid custom port must never fall back to 22 or 2222.
        let invalid = Connection {
            port: "70000".into(),
            ..conn.clone()
        };
        assert!(invalid.request(rules::read("nat")).is_err());
        let agent = Connection {
            auth: Auth::Agent,
            ..conn.clone()
        };
        let non_interactive = agent.request(rules::read("nat")).unwrap();
        assert!(!non_interactive.interactive);
        assert!(non_interactive
            .args
            .iter()
            .any(|arg| arg == "-oBatchMode=yes"));
        // A JumpServer key login may still need keyboard-interactive OTP/login confirmation.
        let key = Connection {
            auth: Auth::Key,
            key: std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            ..conn
        };
        let key_req = key.request(rules::read("nat")).unwrap();
        assert!(key_req
            .args
            .iter()
            .any(|arg| arg == "-oPreferredAuthentications=publickey,keyboard-interactive"));
    }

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
                if delete {
                    // Deletion uses the serialized rule, as it would after loading the remote table.
                    rule.advanced = true;
                    rule.spec = "-j SNAT --to-source 192.0.2.42 -m comment --comment \"LAN 'network' $HOME\"".into();
                }
                let action = rule.action("nat", delete).unwrap();
                let out = run(rules::guarded("nat", snapshot, &action), false);
                assert!(out.status.success(), "{out:?}");
                let args = String::from_utf8(out.stdout).unwrap();
                assert!(args.lines().any(|a| a == op));
                assert!(args.contains(&rule.comment));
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
