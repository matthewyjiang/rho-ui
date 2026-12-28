"""Reuse the Mac's rho-mobile identity and Apple's existing profiles. No Xcode or Apple writes."""

import base64
import datetime
import getpass
import http.client
import json
import os
import plistlib
import re
import resource
import secrets
import shutil
import ssl
import subprocess
import sys
import tempfile
import time
import warnings
from pathlib import Path
from urllib.parse import urlencode

sys.path.insert(0, str(Path(__file__).resolve().parent))
import signing
from signing import Failure, require

OWNER = 'matthewyjiang'
REPO = OWNER + '/rho-ui'
ENVIRONMENT = 'ios-signing'
APP = signing.TARGETS['Rho']
NSE = signing.TARGETS['RhoNotifications']
SECRETS = ('IOS_ASC_KEY_P8', 'IOS_ASC_KEY_ID', 'IOS_ASC_ISSUER_ID', 'IOS_DEVELOPMENT_TEAM',
           'IOS_DEVELOPMENT_P12_BASE64', 'IOS_DEVELOPMENT_P12_PASSWORD',
           'IOS_APP_PROFILE_BASE64', 'IOS_NSE_PROFILE_BASE64')
API = 'api.appstoreconnect.apple.com'
OPENSSL = '/usr/bin/openssl'
SECURITY = '/usr/bin/security'


MIN_VALIDITY = datetime.timedelta(days=30)
KEYCHAIN_ITEM = ('-a', 'rho-mobile', '-s', APP + '.signing-setup')


def child_env():
    kept = ('HOME', 'USER', 'LOGNAME', 'TMPDIR', 'GH_CONFIG_DIR', 'XDG_CONFIG_HOME', 'DEVELOPER_DIR')
    env = {name: os.environ[name] for name in kept if name in os.environ}
    env.update(PATH='/usr/bin:/bin:/usr/sbin:/sbin', LC_ALL='C', GH_HOST='github.com',
               GH_PROMPT_DISABLED='1', GH_NO_UPDATE_NOTIFIER='1')
    return env


def attempt(*args, data=b'', fds=()):
    return subprocess.run([str(arg) for arg in args], input=data, capture_output=True, cwd='/',
                          env=child_env(), pass_fds=fds)


def tool(reason, *args, **options):
    result = attempt(*args, **options)
    require(result.returncode == 0, reason)
    return result.stdout


class Apple:
    def __init__(self, path, issuer):
        self.path, self.issuer = path, issuer
        self.key_id = path.stem[len('AuthKey_'):]
        self.key = path.read_bytes()

    def token(self):
        encode = lambda data: base64.urlsafe_b64encode(data).rstrip(b'=')
        now = int(time.time())
        head = {'alg': 'ES256', 'kid': self.key_id, 'typ': 'JWT'}
        # Apple accepts at most 20 minutes; each request signs its own token.
        claims = {'iss': self.issuer, 'iat': now, 'exp': now + 300, 'aud': 'appstoreconnect-v1'}
        message = b'.'.join(encode(json.dumps(part).encode()) for part in (head, claims))
        # The key goes through a pipe: neither its text nor its path is an argument.
        reader, writer = os.pipe()
        try:
            with os.fdopen(writer, 'wb') as pipe:
                pipe.write(self.key)
            der = tool('This API key cannot sign. Download it again.', OPENSSL, 'dgst', '-sha256', '-sign',
                       f'/dev/fd/{reader}', data=message, fds=(reader,))
        finally:
            os.close(reader)
        size = der[3]
        numbers = der[4:4 + size], der[6 + size:]
        return message + b'.' + encode(b''.join(int.from_bytes(n, 'big').to_bytes(32, 'big') for n in numbers))

    def list(self, step, path, **query):
        headers = {'Authorization': 'Bearer ' + self.token().decode(), 'Content-Type': 'application/json'}
        connection = http.client.HTTPSConnection(API, timeout=60, context=ssl.create_default_context())
        try:
            connection.request('GET', path + ('?' + urlencode(query) if query else ''), headers=headers)
            response = connection.getresponse()
            status, answer = response.status, response.read()
            require(status == 200, f'{step}: HTTP {status} from Apple.')
            document = json.loads(answer)
            require(not document.get('links', {}).get('next'), f'{step}: more results than setup reads.')
            return document['data']
        finally:
            connection.close()


APP_QUERY = {'filter[bundleId]': APP, 'fields[apps]': 'bundleId', 'limit': 200}


def has_app(rows):
    return any(row['attributes']['bundleId'] == APP for row in rows)


def is_key(path):
    # An App Store Connect key is 257 bytes; 4096 only rejects an unrelated file.
    return (re.fullmatch(r'AuthKey_[A-Za-z0-9]+\.p8', path.name) and path.is_file() and not path.is_symlink()
            and path.stat().st_size <= 4096 and path.read_bytes().startswith(b'-----BEGIN PRIVATE KEY-----'))


def choose_key():
    issuer = private('Issuer ID (Users and Access > Integrations > Team Keys, hidden): ').lower()
    require(re.fullmatch('[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}', issuer), 'That is not an Issuer ID.')
    path = Path(private('Absolute path to Admin team key AuthKey_<Key ID>.p8 (hidden, no quotes): ')).expanduser()
    require(path.is_absolute() and is_key(path), 'Expected the unrenamed team API key.')
    return Apple(path, issuer)


class Team:
    """What exists now. Reads only."""

    def __init__(self, apple, public_key):
        require(has_app(apple.list('Read the app record', '/v1/apps', **APP_QUERY)),
                'This key cannot see the rho app record in App Store Connect.')
        devices = apple.list('Read devices', '/v1/devices', **{
            'filter[status]': 'ENABLED', 'filter[platform]': 'IOS', 'fields[devices]': 'udid,deviceClass,status',
            'limit': 200})
        self.phones = {row['attributes']['udid'] for row in devices if row['attributes']['deviceClass'] == 'IPHONE'
                       and row['attributes']['status'] == 'ENABLED'}
        require(self.phones, 'No enabled iPhone is registered. Copy its UDID from Xcode > Window > Devices and '
                             'Simulators, add it at developer.apple.com/account/resources/devices, then rerun.')
        rows = apple.list('Read App IDs', '/v1/bundleIds', **{'filter[identifier]': f'{APP},{NSE}', 'limit': 200})
        # Apple's filter can match more than the exact identifier.
        self.ids = {row['attributes']['identifier']: row for row in rows
                    if row['attributes']['identifier'] in (APP, NSE)}
        # Apple's spec lists `limit` for capabilities too, but its live API refuses any with a 400.
        self.push = APP in self.ids and any(
            row['attributes']['capabilityType'] == 'PUSH_NOTIFICATIONS'
            for row in apple.list('Read capabilities', f"/v1/bundleIds/{self.ids[APP]['id']}/bundleIdCapabilities"))
        self.certificates = development_certificates(apple)
        details = [certificate_details(content) for content in self.certificates.values()]
        cutoff = datetime.datetime.now(datetime.timezone.utc) + MIN_VALIDITY
        ours = [row for row in details if row['public'] == public_key and row['expires'] > cutoff]
        self.certificate = max(ours, key=lambda row: row['expires'])['der'] if ours else None
        teams = {row['team'] for row in details}
        prefixes = {row['attributes']['seedId'] for row in self.ids.values() if row['attributes'].get('seedId')}
        require(len(teams | prefixes) <= 1, 'The App IDs and certificates do not share one team prefix. '
                                            'The release workflow requires that.')

def development_certificates(apple):
    rows = apple.list('Read certificates', '/v1/certificates',
                      **{'filter[certificateType]': 'DEVELOPMENT', 'limit': 200})
    return {row['id']: base64.b64decode(row['attributes']['certificateContent']) for row in rows}


def certificate_details(der):
    text = tool('Apple returned an unreadable certificate.', OPENSSL, 'x509', '-inform', 'DER', '-noout', '-pubkey',
                '-subject', '-enddate', '-nameopt', 'RFC2253', data=der).decode()
    key = re.search('-----BEGIN PUBLIC KEY-----(.*?)-----END PUBLIC KEY-----', text, re.S)
    team = re.findall(r'(?:=|,)\s*OU=([A-Z0-9]{10})(?=,|$)', text, re.M)
    end = re.search('notAfter=(.*)', text)
    require(key and len(team) == 1 and end, 'Apple returned a certificate without one team.')
    expires = datetime.datetime.strptime(end[1].strip(), '%b %d %H:%M:%S %Y %Z')
    return {'der': der, 'public': key[1].split(), 'team': team[0],
            'expires': expires.replace(tzinfo=datetime.timezone.utc)}


def existing_profiles(apple, team, team_id):
    rows = apple.list('Read development profiles', '/v1/profiles', **{
        'filter[profileType]': 'IOS_APP_DEVELOPMENT', 'filter[profileState]': 'ACTIVE',
        'fields[profiles]': 'profileContent,expirationDate', 'limit': 200})
    profiles = {}
    for row in sorted(rows, key=lambda row: row['attributes']['expirationDate'], reverse=True):
        content = base64.b64decode(row['attributes']['profileContent'])
        decoded = plistlib.loads(tool('Cannot read a profile.', SECURITY, 'cms', '-D', data=content))
        for target, bundle in signing.TARGETS.items():
            if decoded['Entitlements'].get('application-identifier') != f'{team_id}.{bundle}' or target in profiles:
                continue
            try:
                check_profile(target, team_id, decoded, team.certificate, team.phones)
            except Failure:
                continue
            profiles[target] = content
    require(len(profiles) == len(signing.TARGETS), 'No matching active development profile for both bundles.')
    return profiles


def check_profile(target, team_id, decoded, certificate, phones):
    bundle = signing.TARGETS[target]
    groups = [f'{team_id}.{bundle}', f'{team_id}.{APP}.shared']
    expected = {'application-identifier': groups[0], 'com.apple.developer.team-identifier': team_id,
                'get-task-allow': True, 'keychain-access-groups': groups, 'aps-environment': 'development'}
    signing.validate_claims(target, team_id, {'CFBundleIdentifier': bundle, 'RhoKeychainAccessGroup': groups[1]},
                            expected, decoded, development=True)
    now = datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None)
    require(decoded['ExpirationDate'] > now, f'{target}: the profile has expired.')
    require(certificate in decoded['DeveloperCertificates'], f'{target}: the profile lacks this certificate.')
    require(phones & set(decoded.get('ProvisionedDevices', [])), f'{target}: the profile lacks a registered iPhone.')
    require(re.fullmatch('[0-9a-fA-F-]+', decoded['UUID']), f'{target}: invalid profile identifier.')


class GitHub:
    def __init__(self):
        # The owner's PATH finds gh; children get a fixed one.
        self.gh = shutil.which('gh')
        require(self.gh, 'Install the GitHub CLI (cli.github.com) and run: gh auth login')

    def get(self, path):
        return json.loads(tool('GitHub did not answer. Check the network and run: gh auth status',
                               self.gh, 'api', '--hostname', 'github.com', path))

    def names(self, path, kind):
        document = self.get(f'{path}?per_page=100')
        rows = document[kind]
        require(document['total_count'] == len(rows), 'Too many GitHub settings to check.')
        return {row['name'] for row in rows}

    def check(self):
        repo = f'repos/{REPO}'
        environment = f'{repo}/environments/{ENVIRONMENT}'
        require(self.get('user')['login'] == OWNER, f'Sign in to GitHub as {OWNER}: gh auth switch')
        details = self.get(repo)
        require(details['full_name'] == REPO and not details['fork'] and details['permissions']['admin'],
                f'Admin access to {REPO} is required.')
        require(self.get(f'{repo}/branches/main')['protected'], 'The main branch is not protected.')
        config = self.get(environment)
        require(config['deployment_branch_policy'] == {'protected_branches': False, 'custom_branch_policies': True},
                'Select deployment branches and tags for ios-signing.')
        reviewers = [entry['reviewer'].get('login') for rule in config['protection_rules']
                     if rule['type'] == 'required_reviewers' and not rule.get('prevent_self_review')
                     for entry in rule['reviewers']]
        require(reviewers == [OWNER], 'Require the owner alone as reviewer and allow self-review.')
        rules = self.get(f'{environment}/deployment-branch-policies')
        allowed = {(rule['name'], rule['type']) for rule in rules['branch_policies']}
        require(rules['total_count'] == 2 and allowed == {('main', 'branch'), ('v*', 'tag')},
                'Allow only branch main and tags v*.')
        variables = (self.names(f'{repo}/actions/variables', 'variables')
                     | self.names(f'{environment}/variables', 'variables'))
        require('IOS_SIGNING_ENABLED' not in variables, 'Signing is enabled. Setup runs only while it is off.')
        require(not self.names(f'{repo}/actions/secrets', 'secrets') & set(SECRETS),
                'A new secret name exists at repository level. It belongs only in the environment.')
        stored = self.names(f'{environment}/secrets', 'secrets')
        require(stored <= set(SECRETS), f'{ENVIRONMENT} has a secret this setup does not know.')
        return stored

    def store(self, values):
        for name, value in values.items():
            require(0 < len(value) <= 48 * 1024, f'{name} is {len(value)} bytes; GitHub accepts 1 to 49152.')
        for name in SECRETS:
            tool(f'GitHub did not confirm {name}. Keep signing off and rerun to store all eight again.',
                 self.gh, 'secret', 'set', name, '-R', REPO, '--env', ENVIRONMENT, data=values[name])
        require(self.check() == set(SECRETS), 'GitHub does not list all eight secrets. Rerun.')


def private(prompt):
    with warnings.catch_warnings():
        # Without a terminal, getpass would echo the answer.
        warnings.simplefilter('error', getpass.GetPassWarning)
        return getpass.getpass(prompt).strip()


def setup(work):
    github = GitHub()
    github.check()
    root = Path.home() / 'Library/Application Support/rho-mobile-signing'
    key = root / 'signing-key.pem'
    require(key.is_file() and not key.is_symlink(), 'Restore the rho-mobile signing key from backup.')
    apple = choose_key()
    password = tool('Unlock the login keychain.', SECURITY, 'find-generic-password', *KEYCHAIN_ITEM, '-w').strip()
    public = tool('Cannot open the saved signing key.', OPENSSL, 'rsa', '-in', key, '-passin', 'stdin',
                  '-pubout', data=password + b'\n').decode().split('-----')[2].split()
    team = Team(apple, public)
    require(team.push and NSE in team.ids and team.certificate,
            'Missing App ID, push capability or matching development certificate valid for another month.')
    certificate = team.certificate
    details = certificate_details(certificate)
    team_id = details['team']
    pem = ssl.DER_cert_to_PEM_cert(certificate).encode()
    (work / 'certificate.pem').write_bytes(pem)
    p12_password = secrets.token_hex(32)
    p12 = tool('Cannot package the identity.', OPENSSL, 'pkcs12', '-export', '-inkey', key, '-in',
               work / 'certificate.pem', '-passin', 'stdin', '-passout', 'stdin',
               data=password + b'\n' + p12_password.encode() + b'\n')
    profiles = existing_profiles(apple, team, team_id)
    print('Confirm administrator bypass is disabled in ios-signing before continuing.')
    require(input(f'Replace all eight signing secrets in {REPO} / {ENVIRONMENT}? Type STORE: ') == 'STORE',
            'Cancelled before writing secrets.')
    github.check()
    github.store({
        'IOS_ASC_KEY_P8': base64.b64encode(apple.key), 'IOS_ASC_KEY_ID': apple.key_id.encode(),
        'IOS_ASC_ISSUER_ID': apple.issuer.encode(), 'IOS_DEVELOPMENT_TEAM': team_id.encode(),
        'IOS_DEVELOPMENT_P12_BASE64': base64.b64encode(p12), 'IOS_DEVELOPMENT_P12_PASSWORD': p12_password.encode(),
        'IOS_APP_PROFILE_BASE64': base64.b64encode(profiles['Rho']),
        'IOS_NSE_PROFILE_BASE64': base64.b64encode(profiles['RhoNotifications'])})
    print('All eight secrets are stored. Signing is still off.')


def main():
    os.umask(0o077)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    for name in ('SSL_CERT_FILE', 'SSL_CERT_DIR'):
        os.environ.pop(name, None)
    try:
        require(sys.platform == 'darwin' and os.getuid() != 0, 'Run this on the Mac, without sudo.')
        require(sys.flags.isolated and sys.stdin.isatty() and sys.stdout.isatty(),
                'Run the documented command in a Terminal window.')
        with tempfile.TemporaryDirectory() as work:
            setup(Path(work).resolve())
    except Failure as reason:
        sys.exit(f'\nStopped: {reason}')
    except (KeyboardInterrupt, EOFError):
        sys.exit('\nStopped. Rerun to continue; all eight secrets will be replaced.')
    except Exception as error:
        # The type and line locate a bug without printing any value.
        frame = error.__traceback__
        while frame.tb_next:
            frame = frame.tb_next
        sys.exit(f'\nStopped unexpectedly ({type(error).__name__}, line {frame.tb_lineno}). Rerun, or '
                 'report this line.')


if __name__ == '__main__':
    main()
