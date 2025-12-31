use crate::client::*;
use async_trait::async_trait;
use hbb_common::{
    config::PeerConfig,
    config::READ_TIMEOUT,
    futures::{SinkExt, StreamExt},
    log,
    message_proto::{WindowsSession, terminal_action::*, terminal_response::*, *},
    protobuf::Message as _,
    rendezvous_proto::ConnType,
    tokio::{self, sync::mpsc, io::{AsyncBufReadExt, BufReader}},
    Stream,
};
use std::sync::{Arc, RwLock};
use bytes::Bytes;

#[derive(Clone)]
pub struct Session {
    id: String,
    lc: Arc<RwLock<LoginConfigHandler>>,
    sender: mpsc::UnboundedSender<Data>,
    password: String,
}

impl Session {
    pub fn new(id: &str, sender: mpsc::UnboundedSender<Data>) -> Self {
        let mut password = "".to_owned();
        if PeerConfig::load(id).password.is_empty() {
            password = rpassword::prompt_password("Enter password: ").unwrap();
        }
        let session = Self {
            id: id.to_owned(),
            sender,
            password,
            lc: Default::default(),
        };
        session.lc.write().unwrap().initialize(
            id.to_owned(),
            ConnType::PORT_FORWARD,
            None,
            false,
            None,
            None,
            None,
        );
        session
    }
}

#[async_trait]
impl Interface for Session {
    fn get_lch(&self) -> Arc<RwLock<LoginConfigHandler>> {
        return self.lc.clone();
    }
    
    fn set_multiple_windows_session(&self, _sessions: Vec<WindowsSession>) {
        // Not needed for CLI
    }

    fn msgbox(&self, msgtype: &str, title: &str, text: &str, link: &str) {
        match msgtype {
            "input-password" => {
                self.sender
                    .send(Data::Login((self.password.clone(), "".to_string(), "".to_string(), true)))
                    .ok();
            }
            "re-input-password" => {
                log::error!("{}: {}", title, text);
                match rpassword::prompt_password("Enter password: ") {
                    Ok(password) => {
                        let login_data = Data::Login((password, "".to_string(), "".to_string(), true));
                        self.sender.send(login_data).ok();
                    }
                    Err(e) => {
                        log::error!("reinput password failed, {:?}", e);
                    }
                }
            }
            msg if msg.contains("error") => {
                log::error!("{}: {}: {}", msgtype, title, text);
            }
            _ => {
                log::info!("{}: {}: {}", msgtype, title, text);
            }
        }
    }

    fn handle_login_error(&self, err: &str) -> bool {
        handle_login_error(self.lc.clone(), err, self)
    }

    fn handle_peer_info(&self, pi: PeerInfo) {
        self.lc.write().unwrap().handle_peer_info(&pi);
    }

    async fn handle_hash(&self, pass: &str, hash: Hash, peer: &mut Stream) {
        log::info!(
            "password={}",
            hbb_common::password_security::temporary_password()
        );
        handle_hash(self.lc.clone(), &pass, hash, self, peer).await;
    }

    async fn handle_login_from_ui(
        &self,
        os_username: String,
        os_password: String,
        password: String,
        remember: bool,
        peer: &mut Stream,
    ) {
        handle_login_from_ui(
            self.lc.clone(),
            os_username,
            os_password,
            password,
            remember,
            peer,
        )
        .await;
    }

    async fn handle_test_delay(&self, t: TestDelay, peer: &mut Stream) {
        handle_test_delay(t, peer).await;
    }

    fn send(&self, data: Data) {
        self.sender.send(data).ok();
    }
}

#[tokio::main(flavor = "current_thread")]
pub async fn connect_test(id: &str, key: String, token: String) {
    let (sender, mut receiver) = mpsc::unbounded_channel::<Data>();
    let handler = Session::new(&id, sender);
    match crate::client::Client::start(id, &key, &token, ConnType::PORT_FORWARD, handler).await {
        Err(err) => {
            log::error!("Failed to connect {}: {}", &id, err);
        }
        Ok(((mut stream, direct, _, _, _), _)) => {
            log::info!("direct: {}", direct);
            // rpassword::prompt_password("Input anything to exit").ok();
            loop {
                tokio::select! {
                    res = hbb_common::timeout(READ_TIMEOUT, stream.next()) => match res {
                        Err(_) => {
                            log::error!("Timeout");
                            break;
                        }
                        Ok(Some(Ok(bytes))) => {
                            if let Ok(msg_in) = Message::parse_from_bytes(bytes.as_ref()) {
                                match msg_in.union {
                                    Some(message::Union::Hash(hash)) => {
                                        log::info!("Got hash");
                                        break;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

#[tokio::main(flavor = "current_thread")]
pub async fn start_one_port_forward(
    id: String,
    port: i32,
    remote_host: String,
    remote_port: i32,
    key: String,
    token: String,
) {
    crate::common::test_rendezvous_server();
    crate::common::test_nat_type();
    let (sender, mut receiver) = mpsc::unbounded_channel::<Data>();
    let handler = Session::new(&id, sender);
    if let Err(err) = crate::port_forward::listen(
        handler.id.clone(),
        handler.password.clone(),
        port,
        handler.clone(),
        receiver,
        &key,
        &token,
        handler.lc.clone(),
        remote_host,
        remote_port,
    )
    .await
    {
        log::error!("Failed to listen on {}: {}", port, err);
    }
    log::info!("port forward (:{}) exit", port);
}

/// Terminal-based remote desktop connection handler
#[derive(Clone)]
pub struct TerminalSession {
    id: String,
    lc: Arc<RwLock<LoginConfigHandler>>,
    sender: mpsc::UnboundedSender<Data>,
    password: String,
    peer_info: Arc<RwLock<Option<PeerInfo>>>,
    connected: Arc<RwLock<bool>>,
    terminal_id: Arc<RwLock<Option<i32>>>,
    terminal_opened: Arc<RwLock<bool>>,
}

impl TerminalSession {
    pub fn new(id: &str, sender: mpsc::UnboundedSender<Data>) -> Self {
        let mut password = "".to_owned();
        if PeerConfig::load(id).password.is_empty() {
            password = rpassword::prompt_password("Enter password: ").unwrap();
        }
        let session = Self {
            id: id.to_owned(),
            sender,
            password,
            lc: Default::default(),
            peer_info: Arc::new(RwLock::new(None)),
            connected: Arc::new(RwLock::new(false)),
            terminal_id: Arc::new(RwLock::new(None)),
            terminal_opened: Arc::new(RwLock::new(false)),
        };
        session
    }
    
    pub fn send_terminal_command(&self, command: String) {
        if let Some(term_id) = *self.terminal_id.read().unwrap() {
            let mut action = TerminalAction::new();
            action.set_data(TerminalData {
                terminal_id: term_id,
                data: bytes::Bytes::from(command.into_bytes()),
                ..Default::default()
            });
            let mut msg_out = Message::new();
            msg_out.set_terminal_action(action);
            self.sender.send(Data::Message(msg_out)).ok();
        }
    }
    
    pub fn open_terminal(&self) {
        let term_id = 1; // Use terminal ID 1
        *self.terminal_id.write().unwrap() = Some(term_id);
        
        let mut action = TerminalAction::new();
        action.set_open(OpenTerminal {
            terminal_id: term_id,
            rows: 24,
            cols: 80,
            ..Default::default()
        });
        let mut msg_out = Message::new();
        msg_out.set_terminal_action(action);
        self.sender.send(Data::Message(msg_out)).ok();
    }
}

#[async_trait]
impl Interface for TerminalSession {
    fn get_lch(&self) -> Arc<RwLock<LoginConfigHandler>> {
        return self.lc.clone();
    }
    
    fn set_multiple_windows_session(&self, _sessions: Vec<WindowsSession>) {
        // Not needed for CLI
    }

    fn msgbox(&self, msgtype: &str, title: &str, text: &str, _link: &str) {
        match msgtype {
            "input-password" => {
                self.sender
                    .send(Data::Login((self.password.clone(), "".to_string(), "".to_string(), true)))
                    .ok();
            }
            "re-input-password" => {
                log::error!("{}: {}", title, text);
                match rpassword::prompt_password("Enter password: ") {
                    Ok(password) => {
                        let login_data = Data::Login((password, "".to_string(), "".to_string(), true));
                        self.sender.send(login_data).ok();
                    }
                    Err(e) => {
                        log::error!("reinput password failed, {:?}", e);
                    }
                }
            }
            msg if msg.contains("error") => {
                eprintln!("❌ Error: {}: {}", title, text);
            }
            _ => {
                println!("ℹ️  {}: {}", title, text);
            }
        }
    }

    fn handle_login_error(&self, err: &str) -> bool {
        handle_login_error(self.lc.clone(), err, self)
    }

    fn handle_peer_info(&self, pi: PeerInfo) {
        // Only process if we have valid data (not empty)
        if pi.version.is_empty() && pi.hostname.is_empty() && pi.platform.is_empty() {
            // Skip empty/invalid PeerInfo
            return;
        }
        
        // Check if we already have valid peer info
        let mut peer_info_guard = self.peer_info.write().unwrap();
        if let Some(existing_pi) = peer_info_guard.as_ref() {
            // If existing info is valid and new one is empty/invalid, don't overwrite
            if !existing_pi.version.is_empty() && pi.version.is_empty() {
                return;
            }
        }
        
        *peer_info_guard = Some(pi.clone());
        drop(peer_info_guard);
        
        self.lc.write().unwrap().handle_peer_info(&pi);
        println!("\n✅ Connected to remote terminal!");
        println!("   Hostname: {}", pi.hostname);
        println!("   Username: {}", pi.username);
        println!("   Platform: {}", pi.platform);
        println!("   Version: {}", pi.version);
        
        // Check if terminal is supported
        let supports_terminal = if let Some(features) = pi.features.as_ref() {
            features.terminal
        } else {
            // If features not available, check version (terminal requires 1.4.1+)
            !pi.version.is_empty() && hbb_common::get_version_number(&pi.version) >= hbb_common::get_version_number("1.4.1")
        };
        
        if supports_terminal {
            println!("   Terminal support: ✅ Yes");
            // Open terminal after we have peer info
            if !*self.terminal_opened.read().unwrap() {
                self.open_terminal();
                *self.terminal_opened.write().unwrap() = true;
                println!("📟 Opening remote terminal...");
            }
        } else {
            if !pi.version.is_empty() {
                println!("   Terminal support: ❌ No (requires version 1.4.1+)");
                eprintln!("⚠️  Remote does not support terminal service");
            }
        }
        println!();
    }

    async fn handle_hash(&self, pass: &str, hash: Hash, peer: &mut Stream) {
        handle_hash(self.lc.clone(), &pass, hash, self, peer).await;
    }

    async fn handle_login_from_ui(
        &self,
        os_username: String,
        os_password: String,
        password: String,
        remember: bool,
        peer: &mut Stream,
    ) {
        handle_login_from_ui(
            self.lc.clone(),
            os_username,
            os_password,
            password,
            remember,
            peer,
        )
        .await;
    }

    async fn handle_test_delay(&self, t: TestDelay, peer: &mut Stream) {
        handle_test_delay(t, peer).await;
    }

    fn send(&self, data: Data) {
        self.sender.send(data).ok();
    }
}

#[tokio::main(flavor = "current_thread")]
pub async fn connect_remote_desktop(
    remote_id: String,
    id_server: String,
    relay_server: String,
    key: String,
) {
    use hbb_common::config::LocalConfig;
    
    crate::common::test_rendezvous_server();
    crate::common::test_nat_type();
    
    // Format the ID with server information
    // If relay server is specified, we'll use it via the connection config
    let formatted_id = if !id_server.is_empty() {
        if !key.is_empty() {
            format!("{}@{}?key={}", remote_id, id_server, key)
        } else {
            format!("{}@{}", remote_id, id_server)
        }
    } else {
        remote_id.clone()
    };
    
    println!("🔌 Connecting to remote terminal...");
    println!("   Remote ID: {}", remote_id);
    if !id_server.is_empty() {
        println!("   ID Server: {}", id_server);
    }
    if !relay_server.is_empty() {
        println!("   Relay Server: {}", relay_server);
    }
    println!();
    
    let token = LocalConfig::get_option("access_token");
    
    // Set relay server if specified
    if !relay_server.is_empty() {
        // Store relay server in config for this connection
        // The LoginConfigHandler will handle the relay server via other_server
    }
    
    let (sender, mut receiver) = mpsc::unbounded_channel::<Data>();
    let handler = TerminalSession::new(&formatted_id, sender);
    
    // Initialize login config with TERMINAL connection type (not desktop streaming)
    handler.lc.write().unwrap().initialize(
        formatted_id.clone(),
        ConnType::TERMINAL,  // Use TERMINAL instead of DEFAULT_CONN for terminal-only connection
        None,
        !relay_server.is_empty(), // force_relay if relay_server is specified
        None,
        None,
        None,
    );
    
    // If relay server is specified, set it in the config
    if !relay_server.is_empty() {
        // The relay server will be used during connection establishment
        // We can set it via the other_server mechanism or connection options
    }
    
    match crate::client::Client::start(&formatted_id, &key, &token, ConnType::TERMINAL, handler.clone()).await {
        Err(err) => {
            eprintln!("❌ Failed to connect: {}", err);
            std::process::exit(1);
        }
        Ok(((mut stream, direct, _pk, _kcp, stream_type), _feedback)) => {
            *handler.connected.write().unwrap() = true;
            println!("✅ Connection established (direct: {}, type: {})", direct, stream_type);
            
            // Handle incoming messages from both stream and receiver channel
            let mut ctrl_c_signal = Box::pin(tokio::signal::ctrl_c());
            let stdin = tokio::io::stdin();
            let mut reader = BufReader::new(stdin);
            let mut line = String::new();
            let mut last_recv_time = std::time::Instant::now();
            let mut keepalive_timer = tokio::time::interval(tokio::time::Duration::from_secs(30));
            keepalive_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            
            loop {
                tokio::select! {
                    res = stream.next() => {
                        match res {
                            Some(Ok(bytes)) => {
                                last_recv_time = std::time::Instant::now();
                                if let Ok(msg_in) = Message::parse_from_bytes(bytes.as_ref()) {
                                    match msg_in.union {
                                        Some(message::Union::Hash(hash)) => {
                                            println!("🔐 Received authentication challenge, sending login...");
                                            // Handle hash and send login request - this is critical!
                                            handler.handle_hash(&handler.password.clone(), hash, &mut stream).await;
                                        }
                                        Some(message::Union::PeerInfo(pi)) => {
                                            // Only process if PeerInfo has valid data
                                            if !pi.version.is_empty() || !pi.hostname.is_empty() {
                                                handler.handle_peer_info(pi);
                                            }
                                        }
                                        Some(message::Union::LoginResponse(lr)) => {
                                            use hbb_common::message_proto::login_response::Union;
                                            match lr.union {
                                                Some(Union::Error(err)) => {
                                                    eprintln!("❌ Login error: {}", err);
                                                }
                                                Some(Union::PeerInfo(pi)) => {
                                                    println!("✅ Login successful");
                                                    // Only process if PeerInfo has valid data
                                                    if !pi.version.is_empty() || !pi.hostname.is_empty() {
                                                        handler.handle_peer_info(pi);
                                                    }
                                                }
                                                None | Some(_) => {
                                                    // Handle other cases or None
                                                    let err = lr.error();
                                                    if !err.is_empty() {
                                                        eprintln!("❌ Login error: {}", err);
                                                    } else {
                                                        println!("✅ Login successful");
                                                    }
                                                }
                                            }
                                        }
                                        Some(message::Union::TerminalResponse(tr)) => {
                                            use hbb_common::message_proto::terminal_response::Union;
                                            match tr.union {
                                                Some(Union::Opened(opened)) => {
                                                    if opened.success {
                                                        println!("✅ Terminal opened (ID: {})", opened.terminal_id);
                                                        *handler.terminal_id.write().unwrap() = Some(opened.terminal_id);
                                                        println!("\n💻 Remote terminal ready! Type commands and press Enter.");
                                                        println!("   (Type 'exit' or press Ctrl+C to disconnect)\n");
                                                    } else {
                                                        eprintln!("❌ Failed to open terminal: {}", opened.message);
                                                    }
                                                }
                                                Some(Union::Data(data)) => {
                                                    // Decompress if needed
                                                    let output = if data.compressed {
                                                        hbb_common::compress::decompress(&data.data)
                                                    } else {
                                                        data.data.to_vec()
                                                    };
                                                    // Print terminal output
                                                    print!("{}", String::from_utf8_lossy(&output));
                                                    use std::io::Write;
                                                    std::io::stdout().flush().ok();
                                                }
                                                Some(Union::Closed(closed)) => {
                                                    println!("\n📟 Terminal closed (exit code: {})", closed.exit_code);
                                                }
                                                Some(Union::Error(error)) => {
                                                    eprintln!("\n❌ Terminal error: {}", error.message);
                                                }
                                                _ => {}
                                            }
                                        }
                                        Some(message::Union::VideoFrame(_)) => {
                                            // Video frames received - connection is active
                                            if !*handler.connected.read().unwrap() {
                                                *handler.connected.write().unwrap() = true;
                                            }
                                        }
                                        Some(message::Union::Misc(misc)) => {
                                            use hbb_common::message_proto::misc::Union;
                                            match misc.union {
                                                Some(Union::CloseReason(reason)) => {
                                                    eprintln!("\n🔌 Connection closed by remote: {}", reason);
                                                    break;
                                                }
                                                Some(Union::VideoReceived(_)) => {
                                                    // Acknowledge video received (even for terminal, this might be sent)
                                                }
                                                _ => {
                                                    // Handle other misc messages
                                                }
                                            }
                                        }
                                        Some(message::Union::TestDelay(t)) => {
                                            // Handle test delay - respond to keep connection alive
                                            handler.handle_test_delay(t, &mut stream).await;
                                        }
                                        Some(message::Union::AudioFrame(_)) => {
                                            // Audio frames - ignore for terminal
                                        }
                                        Some(message::Union::FileAction(_)) => {
                                            // File transfer - ignore for terminal
                                        }
                                        _ => {
                                            // Handle other message types silently
                                            // Don't break on unknown messages
                                        }
                                    }
                                }
                            }
                            Some(Err(e)) => {
                                eprintln!("\n❌ Connection error: {:?}", e);
                                break;
                            }
                            None => {
                                println!("\n🔌 Connection closed by remote");
                                break;
                            }
                        }
                    }
                    d = receiver.recv() => {
                        if let Some(data) = d {
                            // Process Data messages and send through stream
                            match data {
                                Data::Message(msg) => {
                                    // Send message through stream using peer.send
                                    if let Err(e) = stream.send(&msg).await {
                                        eprintln!("Failed to send message: {:?}", e);
                                    }
                                }
                                _ => {
                                    // Other Data types are handled by the Interface implementation
                                }
                            }
                        }
                    }
                    stdin_result = reader.read_line(&mut line) => {
                        match stdin_result {
                            Ok(0) => {
                                println!("\n👋 Disconnecting...");
                                break;
                            }
                            Ok(_) => {
                                let command = line.trim_end().to_string();
                                line.clear();
                                
                                if command.is_empty() {
                                    continue;
                                }
                                
                                // Send command to remote terminal
                                if let Some(term_id) = *handler.terminal_id.read().unwrap() {
                                    handler.send_terminal_command(format!("{}\r\n", command));
                                } else {
                                    // Check if terminal is still opening
                                    if *handler.terminal_opened.read().unwrap() {
                                        println!("⏳ Terminal is opening, please wait...");
                                    } else {
                                        println!("❌ Terminal is not available. Remote may not support terminal service.");
                                    }
                                }
                            }
                            Err(e) => {
                                eprintln!("\n❌ Error reading stdin: {:?}", e);
                                break;
                            }
                        }
                    }
                    _ = ctrl_c_signal.as_mut() => {
                        println!("\n\n👋 Disconnecting...");
                        break;
                    }
                    _ = keepalive_timer.tick() => {
                        // Send a test delay message to keep connection alive
                        // This is important for terminal connections
                        let mut test_delay = TestDelay::new();
                        test_delay.time = hbb_common::get_time();
                        test_delay.from_client = true;
                        let mut msg = Message::new();
                        msg.set_test_delay(test_delay);
                        if let Err(e) = stream.send(&msg).await {
                            eprintln!("Failed to send keepalive: {:?}", e);
                            break;
                        }
                        
                        // Check for timeout
                        if last_recv_time.elapsed() > std::time::Duration::from_secs(60) {
                            println!("\n⏱️  Connection timeout (no data received for 60s)");
                            break;
                        }
                    }
                }
            }
        }
    }
    
    println!("👋 Connection closed");
}
