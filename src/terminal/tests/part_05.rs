    #[test]
    fn enhanced_read_loop_shutdown_is_bounded_while_reader_is_blocked() {
        let directory = tempfile::tempdir().unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let mut terminal = TerminalState::new();
        terminal.init_term(80, 24);
        terminal.pty_reader = Some(Box::new(CommandBlockedReader {
            entered: entered_tx,
            release: release_rx,
        }));
        let terminal = Arc::new(Mutex::new(terminal));
        let (commands, receiver) = crate::zmodem::runtime::runtime_command_channel();
        let (done_tx, done_rx) = mpsc::channel();
        let read_terminal = Arc::clone(&terminal);
        let receive_path = directory.path().to_path_buf();
        let worker = std::thread::spawn(move || {
            read_loop_with_zmodem(
                read_terminal,
                || {},
                |_| {},
                |_| {},
                crate::zmodem::runtime::RuntimeConfig::new(
                    crate::zmodem::runtime::RuntimeCapability::Local,
                    receive_path,
                    crate::zmodem::runtime::TransferIdentity {
                        transfer_id: 55,
                        generation: 3,
                    },
                    receiver,
                ),
                |_| {},
                |_| {},
            );
            let _ = done_tx.send(());
        });

        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        commands
            .send(crate::zmodem::runtime::RuntimeCommand::Shutdown)
            .unwrap();
        done_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("控制循环必须在 reader 阻塞时有界退出");
        release_tx.send(()).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn link_at_visual_handles_wide_char_spacer_osc8_span_and_rejected_osc8() {
        let mut terminal = TerminalState::new();
        terminal.init_term(80, 24);
        let mut parser = Processor::new();
        let output = concat!(
            "\x1b]8;;file:///tmp/demo.md#L3\x1b\\中文文档.md\x1b]8;;\x1b\\\r\n",
            "\x1b]8;;file:///etc/passwd\x1b\\前缀 https://example.com/ok 后缀\x1b]8;;\x1b\\\r\n"
        );
        parser.advance(terminal.term.as_mut().unwrap(), output.as_bytes());

        // Row 1 (visual_row 从 1 开始，对应 Line(0)):
        // 点击「中」左半格（col=0）与右半格 WIDE_CHAR_SPACER（col=1）均应命中同一完整 OSC 8 span
        let left_hit = terminal
            .link_at_visual(1, 0, true)
            .expect("left half of wide char should hit OSC 8 link");
        let right_hit = terminal
            .link_at_visual(1, 1, true)
            .expect("WIDE_CHAR_SPACER right half should hit OSC 8 link");
        assert_eq!(left_hit, right_hit);
        assert_eq!(
            left_hit.target,
            crate::terminal_links::LinkTarget::LocalPath {
                path: "/tmp/demo.md".into(),
                line: Some(3),
                column: None,
            }
        );
        // "中文文档.md" 占 4*2 + 3 = 11 列
        assert_eq!(left_hit.span.start_col, 0);
        assert_eq!(left_hit.span.end_col, 11);

        // Row 2 (对应 Line(1)): SSH 标签（allow_local_paths = false）下拒绝 file:// OSC 8，回退匹配纯文本 https://
        // 且 span 只覆盖 URL 本体，不被拒绝的 OSC 8 整行覆盖
        let fallback = terminal
            .link_at_visual(2, 8, false)
            .expect("should fall back to plain-text https url");
        assert_eq!(
            fallback.target,
            crate::terminal_links::LinkTarget::Url("https://example.com/ok".into())
        );
        // "前缀 " 占 5 列，"https://example.com/ok" 占 22 列 => [5, 27)
        assert_eq!(fallback.span.start_col, 5);
        assert_eq!(fallback.span.end_col, 27);
    }
