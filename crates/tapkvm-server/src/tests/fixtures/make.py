#!/usr/bin/env python3
"""Rebuild the database fixtures of older releases (test plan group 2, D137).

    python3 crates/tapkvm-server/src/tests/fixtures/make.py [<version>...]

Name only the new version: the tags of old releases can be gone from git.

For each release, the schema and column migrations are read from that
release's own `db/mod.rs` in git (no old binary needed), and a small database
is written as that release left it on disk: `<version>/tapkvm.db` plus its
`tapkvm.db.sha256` sidecar. Contents (the same for every version, where the
columns exist): two admins, "admin" and "ops" (password `fixture-pass-1`), "ops"
with an old **plain** authenticator secret, a paired device, a few
settings and events, and a valid audit chain from GENESIS. The last release also
has its `config.toml`: the tests of a step back read what it knows from there.
"""
import hashlib, os, re, sqlite3, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, '../../../../..'))
RELEASES = {'1.0.0': '8beb1de', '1.0.10': 'v1.0.10', '1.4.0': 'v1.4.0', '1.5.0': 'v1.5.0',
            '1.5.1': 'v1.5.1', '1.6.1': 'server-v1.6.1', '1.7.0': 'server-v1.7.0', '1.7.1': 'server-v1.7.1',
            '1.7.2': 'server-v1.7.2', '1.7.3': 'server-v1.7.3'}
# The last release: its config.toml too, for the tests of a step back to it.
LAST = '1.7.3'
# hash_password("fixture-pass-1") (argon2id, the server's parameters)
PW = '$argon2id$v=19$m=8192,t=2,p=1$K7EGr8G7kUnBmDYSukSh9Q$nUfJ4tXZ9GYgWOzshQ/xgb7mDv4VJrNmOS3Uu07iesk'
TOTP = 'JBSWY3DPEHPK3PXP'
T0 = 1_765_000_000  # seconds; audit and event times are in ms

def source(rev, path='crates/tapkvm-server/src/db/mod.rs'):
    return subprocess.run(['git', '-C', ROOT, 'show', f'{rev}:{path}'],
                          capture_output=True, text=True, check=True).stdout

def steps_of(rev):
    """The SQL and the format number of a release: db/migrate.rs, or db/mod.rs up to 1.7.0 (format 0)."""
    try:
        src = source(rev, 'crates/tapkvm-server/src/db/migrate.rs').split('#[cfg(test)]')[0]
        return src, len(re.findall(r'\bwhat: "', src))
    except subprocess.CalledProcessError:
        return source(rev), 0

def insert(c, table, row):
    cols = {r[1] for r in c.execute(f'PRAGMA table_info({table})')}
    row = {k: v for k, v in row.items() if k in cols}
    c.execute(f'INSERT INTO {table} ({",".join(row)}) VALUES ({",".join("?" * len(row))})', list(row.values()))
    return c.execute('SELECT last_insert_rowid()').fetchone()[0]

def build(version, rev):
    src, number = steps_of(rev)
    schema = '\n'.join(re.findall(r'r#"(.*?)"#', src, re.S)) if number else re.search(r'const SCHEMA: &str = r#"(.*?)"#;', src, re.S).group(1)
    alters = re.findall(r'"(ALTER TABLE [^"]+)"', src)
    d = os.path.join(HERE, version)
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, 'tapkvm.db')
    if os.path.exists(path):
        os.remove(path)
    c = sqlite3.connect(path)
    c.executescript(schema)
    for a in alters:
        try:
            c.execute(a)
        except sqlite3.OperationalError:
            pass  # column already in the schema
    c.execute(f'PRAGMA user_version = {number}')
    admin = insert(c, 'users', dict(username='admin', pw_hash=PW, role='admin', disabled=0, note='', created=T0))
    ops = insert(c, 'users', dict(username='ops', pw_hash=PW, role='admin', disabled=0, note='', created=T0,
                                  totp_secret=TOTP, totp_enabled=1, totp_last_step=0))
    insert(c, 'devices', dict(user_id=ops, name='living room', platform='android', created=T0, last_seen=T0, last_ip='192.168.1.20'))
    for k, v in [('quality.budget_kbps', '3000'), ('rdp.enabled', '0'), ('init.admin_user', 'admin')]:
        insert(c, 'settings', dict(key=k, value=v))
    for i, (lvl, msg) in enumerate([('info', 'capture started'), ('warn', 'signal lost')]):
        insert(c, 'events', dict(ts=(T0 + i) * 1000, level=lvl, source='capture', message=msg))
    prev = 'GENESIS'
    for i, (actor, action, target) in enumerate([('admin', 'login', 'web'), ('admin', 'user.add', 'ops'), ('admin', 'pair', 'living room')]):
        ts = (T0 + 10 + i) * 1000
        h = hashlib.sha256(f'{prev}|{ts}|{actor}|10.0.0.2|{action}|{target}|ok'.encode()).hexdigest()
        insert(c, 'audit', dict(ts=ts, actor=actor, ip='10.0.0.2', action=action, target=target, result='ok', prev_hash=prev, hash=h))
        prev = h
    c.commit()
    c.execute('VACUUM')
    c.close()
    data = open(path, 'rb').read()
    with open(path + '.sha256', 'w') as f:
        f.write(f'{hashlib.sha256(data).hexdigest()}  tapkvm.db\n')
    print(f'{version}: {len(data)} bytes, admin={admin} ops={ops}')

names = sys.argv[1:] or list(RELEASES)
for v in names:
    build(v, RELEASES[v])
if LAST in names:
    with open(os.path.join(HERE, LAST, 'config.toml'), 'w') as f:
        f.write(source(RELEASES[LAST], 'deploy/config.example.toml'))
