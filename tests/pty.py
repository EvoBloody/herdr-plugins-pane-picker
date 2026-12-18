#!/usr/bin/env python3
"""Exercise the real picker binary on an isolated PTY and a local fake API."""
import fcntl
import codecs
import unicodedata
import json
import os
from pathlib import Path
import pty
import re
import select
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
import unittest

BINARY = str(Path(sys.argv.pop(1)).resolve()) if len(sys.argv) > 1 else str(Path(__file__).resolve().parents[1] / 'target/debug/herdr-pane-picker')
ANSI = re.compile(r'\x1b\[[0-?]*[ -/]*[@-~]')

class Screen:
    """Track rendered cells, not concatenated cursor-update output."""
    def __init__(self, width=140, height=36):
        self.width, self.height = width, height
        self.rows = [[' '] * width for _ in range(height)]
        self.x = self.y = 0
        self.pending = ''
        self.decoder = codecs.getincrementaldecoder('utf-8')('replace')

    def feed(self, data):
        self.pending += self.decoder.decode(data)
        while self.pending:
            if self.pending.startswith('\x1b['):
                match = re.match(r'\x1b\[([0-?]*)([ -/]*)([@-~])', self.pending)
                if not match:
                    return
                raw, _, action = match.groups()
                self.pending = self.pending[match.end():]
                if raw.startswith('?'):
                    continue
                values = [int(v) if v else 0 for v in raw.split(';')]
                amount = values[0] or 1
                if action in ('H', 'f'):
                    self.y = min(self.height - 1, amount - 1)
                    self.x = min(self.width - 1, (values[1] or 1) - 1 if len(values) > 1 else 0)
                elif action == 'A': self.y = max(0, self.y - amount)
                elif action == 'B': self.y = min(self.height - 1, self.y + amount)
                elif action == 'C': self.x = min(self.width - 1, self.x + amount)
                elif action == 'D': self.x = max(0, self.x - amount)
                elif action == 'G': self.x = min(self.width - 1, amount - 1)
                elif action == 'd': self.y = min(self.height - 1, amount - 1)
                elif action == 'J':
                    if values[0] in (2, 3):
                        self.rows = [[' '] * self.width for _ in range(self.height)]
                    elif values[0] == 0:
                        self.rows[self.y][self.x:] = [' '] * (self.width - self.x)
                        for row in range(self.y + 1, self.height): self.rows[row] = [' '] * self.width
                elif action == 'K':
                    start, end = (0, self.width) if values[0] == 2 else ((0, self.x + 1) if values[0] == 1 else (self.x, self.width))
                    self.rows[self.y][start:end] = [' '] * (end - start)
                continue
            if self.pending[0] == '\x1b':
                if len(self.pending) < 2: return
                self.pending = self.pending[2:]
                continue
            char, self.pending = self.pending[0], self.pending[1:]
            if char == '\r': self.x = 0
            elif char == '\n': self.newline()
            elif char == '\b': self.x = max(0, self.x - 1)
            elif char.isprintable():
                if unicodedata.combining(char):
                    if self.x > 0: self.rows[self.y][self.x - 1] += char
                    continue
                width = 2 if unicodedata.east_asian_width(char) in ('W', 'F') else 1
                if self.x + width > self.width:
                    self.x = 0
                    self.newline()
                self.rows[self.y][self.x] = char
                if width == 2: self.rows[self.y][self.x + 1] = ''
                self.x += width

    def newline(self):
        self.y += 1
        if self.y >= self.height:
            self.rows.pop(0)
            self.rows.append([' '] * self.width)
            self.y = self.height - 1

    def text(self):
        return '\n'.join(''.join(row).rstrip() for row in self.rows)

class Fixture:
    def __init__(self, count=40, fail_focus=False, check_restore=False, unique_labels=False, process_name="cat", preview_text=None, agent_kind=None):
        self.temp = tempfile.TemporaryDirectory(prefix='picker-pty-')
        self.root = Path(self.temp.name)
        self.calls = []
        self.subscriptions = []
        self.fail_focus = fail_focus
        self.process_name = process_name
        self.preview_text = preview_text
        self.listener = socket.socket(socket.AF_UNIX)
        self.listener.bind(str(self.root / 'api.sock'))
        self.listener.listen(8)
        self.listener.settimeout(0.1)
        self.stop = threading.Event()
        self.snapshot = {
            'version': '0.9.5', 'protocol': 22,
            'workspaces': [{'workspace_id': 'w1', 'number': 1, 'label': 'sample', 'active_tab_id': 'w1:t1'}],
            'tabs': [{'tab_id': 'w1:t1', 'workspace_id': 'w1', 'number': 1, 'label': 'jobs'}],
            'panes': [{'pane_id': f'w1:p{i}', 'tab_id': 'w1:t1', 'workspace_id': 'w1', 'label': f'job {i}' if unique_labels else 'terminal', 'title': f'job {i}', 'cwd': '/sample', 'agent_status': 'idle'} for i in range(1, count + 1)],
            'layouts': [{'tab_id': 'w1:t1', 'focused_pane_id': 'w1:p1'}], 'agents': [], 'focused_pane_id': 'w1:p1',
        }
        if agent_kind:
            self.snapshot['agents'].append({'pane_id': 'w1:p1', 'agent': agent_kind, 'agent_status': 'idle'})
        self.thread = threading.Thread(target=self.serve, daemon=True)
        self.thread.start()
        self.master, self.slave = pty.openpty()
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack('HHHH', 36, 140, 0, 0))
        self.before = termios.tcgetattr(self.slave)
        env = dict(os.environ, TERM='xterm-256color', HERDR_ENV='1', HERDR_SOCKET_PATH=str(self.root / 'api.sock'), HERDR_PLUGIN_CONFIG_DIR=str(self.root / 'config'), HERDR_PLUGIN_CONTEXT_JSON=json.dumps({'focused_pane_id': 'w1:p1'}))
        command = [BINARY, 'run']
        if check_restore:
            # Keep the session leader alive until it inspects the child's restored
            # terminal: macOS revokes the PTY when its session leader exits.
            command = [sys.executable, '-I', '-c',
                       "import subprocess,sys,termios; child=subprocess.run(sys.argv[1:]); attrs=termios.tcgetattr(0); attrs[3] &= ~getattr(termios,'PENDIN',0); print('RESTORED_TERMIOS='+repr(attrs),flush=True); sys.exit(child.returncode)",
                       BINARY, 'run']
        self.proc = subprocess.Popen(command, stdin=self.slave, stdout=self.slave, stderr=self.slave, env=env, start_new_session=True, preexec_fn=lambda: fcntl.ioctl(self.slave, termios.TIOCSCTTY, 0))
        self.output = b''
        self.screen = Screen()

    def serve(self):
        while not self.stop.is_set():
            try:
                conn, _ = self.listener.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            conn.settimeout(1)
            try:
                data = b''
                while b'\n' not in data:
                    chunk = conn.recv(8192)
                    if not chunk:
                        break
                    data += chunk
                request = json.loads(data)
                self.calls.append(request)
                method = request['method']
                if method == 'events.subscribe':
                    # Event subscriptions stay open; the test pushes frames later.
                    conn.sendall((json.dumps({'id': request['id'], 'result': {'type': 'subscription_started'}}) + '\n').encode())
                    self.subscriptions.append(conn)
                    continue
                with conn:
                    if method == 'session.snapshot':
                        result = {'snapshot': self.snapshot, 'type': 'session_snapshot'}
                    elif method == 'pane.process_info':
                        result = {'process_info': {'foreground_processes': [{'name': self.process_name}]}}
                    elif method == 'pane.read':
                        text = self.preview_text if self.preview_text is not None else '\x1b[32mPREVIEW_' + request['params']['pane_id'] + '\x1b[0m\n'
                        result = {'read': {'text': text.replace('{pane_id}', request['params']['pane_id'])}}
                    elif method in ('pane.focus', 'tab.focus', 'workspace.focus'):
                        if self.fail_focus:
                            conn.sendall((json.dumps({'id': request['id'], 'error': {'code': 'pane_not_found', 'message': 'target disappeared'}}) + '\n').encode())
                            continue
                        result = {'type': 'ok'}
                    else:
                        result = {'type': 'unexpected'}
                    conn.sendall((json.dumps({'id': request['id'], 'result': result}) + '\n').encode())
            except (OSError, ValueError):
                pass

    def push_focus_event(self, pane_id='w3:pG'):
        """Simulate the server pushing a pane_focused frame to subscribers."""
        frame = json.dumps({'event': 'pane_focused', 'data': {'pane_id': pane_id, 'type': 'pane_focused', 'workspace_id': 'w3'}}) + '\n'
        for conn in self.subscriptions:
            conn.sendall(frame.encode())

    def read_until(self, text, timeout=4):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if text in self.plain() or text in self.stream_plain():
                return
            if self.proc.poll() is not None:
                break
            ready, _, _ = select.select([self.master], [], [], max(0, end - time.monotonic()))
            if ready:
                try:
                    self.record(os.read(self.master, 65536))
                except OSError:
                    break
        raise AssertionError(f'Expected {text!r}, exit={self.proc.poll()}, output={self.plain()[-1800:]!r}')

    def record(self, data):
        self.output += data
        self.screen.feed(data)

    def plain(self):
        return self.screen.text()

    def stream_plain(self):
        return ANSI.sub('', self.output.decode('utf-8', errors='replace'))

    def send(self, data):
        os.write(self.master, data)

    def wait_exit(self, timeout=3):
        # Drain terminal output while polling waitpid so shutdown cannot block
        # behind an unread PTY buffer.
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            code = self.proc.poll()
            if code is not None:
                return code
            ready, _, _ = select.select([self.master], [], [], min(0.05, max(0, end - time.monotonic())))
            if ready:
                try:
                    self.record(os.read(self.master, 65536))
                except OSError:
                    pass
        raise TimeoutError('Picker child did not exit')

    def close(self):
        if self.proc.poll() is None:
            self.send(b'\x07')
            try:
                self.wait_exit(3)
            except TimeoutError:
                self.proc.kill()
                self.wait_exit(2)
        self.stop.set()
        self.listener.close()
        for conn in self.subscriptions:
            try:
                conn.close()
            except OSError:
                pass
        self.thread.join(timeout=2)
        os.close(self.master)
        os.close(self.slave)
        self.temp.cleanup()

class PickerPtyTests(unittest.TestCase):
    def fixture(self, **kw):
        fixture = Fixture(**kw)
        self.addCleanup(fixture.close)
        return fixture

    def test_screen_probe_reassembles_incremental_cursor_updates(self):
        screen = Screen()
        screen.feed(b'\x1b[2;3HROW199')
        screen.feed(b'\x1b[2;6H000')
        self.assertIn('ROW000', screen.text())
        self.assertNotIn('ROW199', screen.text())

    def test_raw_mode_ctrl_s_cancel_and_terminal_restore(self):
        # With 400 targets no hint is one letter: Ctrl+S cannot accidentally
        # finish a real jump and leave the following cancel byte unread.
        f = self.fixture(count=400, check_restore=True)
        f.read_until('PREVIEW_w1:p1')
        current = termios.tcgetattr(f.slave)
        self.assertFalse(current[0] & termios.IXON, 'Ctrl+S must not stop output')
        self.assertFalse(current[3] & termios.ICANON)
        f.send(b'\x13\x07')
        self.assertEqual(f.wait_exit(3), 0)
        # Darwin sets the kernel's transient PENDIN bit on raw -> canonical
        # restoration even with stdlib tty.setraw/tcsetattr; compare all actual
        # settings and control characters, not this input-reprocessing state.
        restored = f.before.copy()
        restored[3] &= ~getattr(termios, 'PENDIN', 0)
        f.read_until('RESTORED_TERMIOS=' + repr(restored))
        self.assertFalse(any(c['method'].endswith('.focus') for c in f.calls))

    def test_multi_letter_ctrl_hint_focuses_exact_displayed_pane(self):
        f = self.fixture(unique_labels=True)
        f.read_until('PREVIEW_w1:p1')
        match = re.search(r'job (\d+)[^│\r\n^]*\^([a-z]{2,})', f.plain())
        self.assertIsNotNone(match, f.plain()[-2200:])
        number, code = match.groups()
        pane = next(p['pane_id'] for p in f.snapshot['panes'] if p['label'] == f'job {number}')
        f.send(bytes(ord(c) - ord('a') + 1 for c in code))
        self.assertEqual(f.wait_exit(3), 0)
        focuses = [c for c in f.calls if c['method'].endswith('.focus')]
        self.assertEqual([(c['method'], c['params']) for c in focuses], [('pane.focus', {'pane_id': pane})])

    def test_failed_focus_stays_open_and_does_not_fallback(self):
        f = self.fixture(count=2, fail_focus=True)
        f.read_until('PREVIEW_w1:p1')
        f.send(b'\r')
        f.read_until('pane_not_found')
        self.assertIsNone(f.proc.poll())
        self.assertEqual([c['method'] for c in f.calls if c['method'].endswith('.focus')], ['pane.focus'])
        f.send(b'\x07')
        self.assertEqual(f.wait_exit(3), 0)

    def test_resize_tiny_and_restore_without_mutating_target(self):
        f = self.fixture(count=2)
        f.read_until('PREVIEW_w1:p1')
        f.output = b''
        fcntl.ioctl(f.slave, termios.TIOCSWINSZ, struct.pack('HHHH', 5, 20, 0, 0))
        os.kill(f.proc.pid, signal.SIGWINCH)
        f.read_until('Too small')
        f.output = b''
        fcntl.ioctl(f.slave, termios.TIOCSWINSZ, struct.pack('HHHH', 36, 140, 0, 0))
        os.kill(f.proc.pid, signal.SIGWINCH)
        f.read_until('Terminal preview')
        f.send(b'\x07')
        self.assertEqual(f.wait_exit(3), 0)
        self.assertTrue(all(c['method'] in ('session.snapshot', 'pane.read', 'pane.process_info', 'events.subscribe') for c in f.calls))

    def test_text_preview_wraps_long_output_without_modifying_target(self):
        f = self.fixture(count=2, process_name='cat', preview_text='word ' * 300 + 'RIGHT_EDGE')
        f.read_until('RIGHT_EDGE')
        f.read_until('wrap')
        f.send(b'\x07')
        self.assertEqual(f.wait_exit(3), 0)
        self.assertTrue(all(c['method'] in ('session.snapshot', 'pane.read', 'pane.process_info', 'events.subscribe') for c in f.calls))

    def test_shift_right_scrolls_tui_and_unknown_without_changing_selection(self):
        for process_name in ('nvim', 'unknown-app'):
            with self.subTest(process=process_name):
                f = self.fixture(count=2, process_name=process_name, preview_text='LEFT_EDGE' + 'A' * 120 + 'RIGHT_EDGE')
                f.read_until('LEFT_EDGE')
                f.read_until('scroll')
                f.output = b''
                f.send(b'\x1b[1;2C' * 40)
                f.read_until('RIGHT_EDGE')
                self.assertTrue(all(c['params']['pane_id'] == 'w1:p1' for c in f.calls if c['method'] == 'pane.read'))
                self.assertFalse(any(c['method'].endswith('.focus') for c in f.calls))
                f.send(b'\x07')
                self.assertEqual(f.wait_exit(3), 0)

    def test_preview_vertical_scroll_does_not_select_but_tree_wheel_does(self):
        text = '\n'.join(f'ROW{i:03d}' for i in range(200)) + '\nPREVIEW_{pane_id}'
        f = self.fixture(count=2, process_name='cat', preview_text=text)
        f.read_until('PREVIEW_w1:p1')
        f.output = b''
        f.send(b'\x1b[1;2A' * 4 + b'\x1b[<64;110;20M' * 80)
        f.read_until('ROW000')
        self.assertFalse(any(c['params']['pane_id'] != 'w1:p1' for c in f.calls if c['method'] == 'pane.read'))
        f.send(b'\x1b[<65;20;12M')
        f.read_until('PREVIEW_w1:p2')
        self.assertFalse(any(c['method'].endswith('.focus') for c in f.calls))
        f.send(b'\x07')
        self.assertEqual(f.wait_exit(3), 0)

    def test_hover_selects_without_focus_and_left_click_jumps(self):
        f = self.fixture(count=2)
        f.read_until('PREVIEW_w1:p1')
        f.output = b''
        # Moving the mouse over the second pane row (tree inner starts at row 6)
        # must select it and switch the preview without focusing anything.
        f.send(b'\x1b[<35;20;10M')
        f.read_until('PREVIEW_w1:p2')
        self.assertFalse(any(c['method'].endswith('.focus') for c in f.calls))
        # Left click on the same row jumps to the pane and closes the picker.
        f.send(b'\x1b[<0;20;10M')
        self.assertEqual(f.wait_exit(3), 0)
        focus = [c for c in f.calls if c['method'] == 'pane.focus']
        self.assertEqual(len(focus), 1)
        self.assertEqual(focus[0]['params'], {'pane_id': 'w1:p2'})

    def test_focus_loss_event_closes_the_picker(self):
        f = self.fixture(count=2)
        f.read_until('PREVIEW_w1:p1')
        # The picker subscribes to pane focus changes on startup; when Herdr
        # pushes pane_focused (focus moved to another pane), it closes itself.
        self.assertTrue(any(c['method'] == 'events.subscribe' for c in f.calls))
        f.push_focus_event('w3:pG')
        self.assertEqual(f.wait_exit(3), 0)

    def test_agent_metadata_keeps_scroll_mode_even_when_process_is_a_stream_tool(self):
        f = self.fixture(count=2, process_name='cat', agent_kind='demo-agent',
                         preview_text='LEFT_EDGE' + 'A' * 120 + 'RIGHT_EDGE')
        f.read_until('LEFT_EDGE')
        self.assertNotIn('RIGHT_EDGE', f.plain())
        f.send(b'\x1b[1;2C' * 40)
        f.read_until('RIGHT_EDGE')
        f.send(b'\x07')
        self.assertEqual(f.wait_exit(3), 0)

if __name__ == '__main__':
    unittest.main(verbosity=2)
