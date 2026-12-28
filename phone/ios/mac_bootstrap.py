"""Reuse the Mac's rho-mobile identity and Apple's existing profiles. Ask before provisioning with Xcode."""

import base64
import datetime
import fcntl
import getpass
import hashlib
import http.client
import json
import os
import plistlib
import re
import resource
import secrets
import shutil
import signal
import ssl
import subprocess
import sys
import tempfile
import time
import warnings
from pathlib import Path
from urllib.parse import urlencode

IOS = Path(__file__).resolve().parent
sys.path.insert(0, str(IOS))
import signing
from signing import Failure, require

OWNER = 'matthewyjiang'
REPO = OWNER + '/rho-ui'
ENVIRONMENT = 'ios-signing'
APP = signing.TARGETS['Rho']
NSE = signing.TARGETS['RhoNotifications']
SECRETS = {
    'IOS_ASC_KEY_P8': 'App Store Connect team private key',
    'IOS_ASC_KEY_ID': 'its key ID',
    'IOS_ASC_ISSUER_ID': 'its issuer ID',
    'IOS_DEVELOPMENT_TEAM': 'Apple team ID',
    'IOS_DEVELOPMENT_P12_BASE64': 'encrypted development key and certificate',
    'IOS_DEVELOPMENT_P12_PASSWORD': 'password for that package',
    'IOS_APP_PROFILE_BASE64': 'app development profile',
    'IOS_NSE_PROFILE_BASE64': 'notification extension development profile',
}
API = 'api.appstoreconnect.apple.com'
OPENSSL = '/usr/bin/openssl'
SECURITY = '/usr/bin/security'
XCODEBUILD = '/usr/bin/xcodebuild'
CODESIGN = '/usr/bin/codesign'

MIN_VALIDITY = datetime.timedelta(days=30)
KEYCHAIN_ITEM = ('-a', 'rho-mobile', '-s', APP + '.signing-setup')


def child_env(home=None):
    """Only what the tools need: no GH_DEBUG, tokens, proxies or OpenSSL overrides."""
    kept = ('HOME', 'USER', 'LOGNAME', 'TMPDIR', 'GH_CONFIG_DIR', 'XDG_CONFIG_HOME', 'DEVELOPER_DIR')
    env = {name: os.environ[name] for name in kept if name in os.environ}
    env.update(PATH='/usr/bin:/bin:/usr/sbin:/sbin', LC_ALL='C', GH_HOST='github.com',
               GH_PROMPT_DISABLED='1', GH_NO_UPDATE_NOTIFIER='1')
    if home:
        # Xcode leaves lock files in TMPDIR, so that goes with the throwaway home too.
        env.update(HOME=str(home), CFFIXED_USER_HOME=str(home), TMPDIR=str(home))
    return env


def attempt(*args, data=b'', home=None, fds=()):
    return subprocess.run([str(arg) for arg in args], input=data, capture_output=True, cwd='/',
                          env=child_env(home), pass_fds=fds)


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
        if not decoded.get('Name', '').startswith('iOS Team Provisioning Profile:'):
            continue
        for target, bundle in signing.TARGETS.items():
            if decoded['Entitlements'].get('application-identifier') != f'{team_id}.{bundle}' or target in profiles:
                continue
            try:
                check_profile(target, team_id, decoded, team.certificate, team.phones)
            except Failure:
                continue
            profiles[target] = content
    require(len(profiles) == len(signing.TARGETS), 'Apple did not return both managed profiles. Try Xcode below.')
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


def stub_project(root):
    objects = {
        'P': {'isa': 'PBXProject', 'buildConfigurationList': 'PL', 'compatibilityVersion': 'Xcode 14.0',
              'mainGroup': 'G', 'targets': ['T'], 'projectDirPath': '', 'projectRoot': ''},
        'G': {'isa': 'PBXGroup', 'children': ['F', 'A'], 'sourceTree': '<group>'},
        'F': {'isa': 'PBXFileReference', 'lastKnownFileType': 'sourcecode.c.c', 'path': 'main.c',
              'sourceTree': '<group>'},
        'A': {'isa': 'PBXFileReference', 'explicitFileType': 'wrapper.application', 'path': 'Stub.app',
              'sourceTree': 'BUILT_PRODUCTS_DIR'},
        'B': {'isa': 'PBXBuildFile', 'fileRef': 'F'},
        'S': {'isa': 'PBXSourcesBuildPhase', 'buildActionMask': '2147483647', 'files': ['B'],
              'runOnlyForDeploymentPostprocessing': '0'},
        'T': {'isa': 'PBXNativeTarget', 'name': 'Stub', 'productName': 'Stub', 'productReference': 'A',
              'productType': 'com.apple.product-type.application', 'buildConfigurationList': 'TL',
              'buildPhases': ['S'], 'buildRules': [], 'dependencies': []},
        'PL': {'isa': 'XCConfigurationList', 'buildConfigurations': ['PC'], 'defaultConfigurationName': 'Release'},
        'TL': {'isa': 'XCConfigurationList', 'buildConfigurations': ['TC'], 'defaultConfigurationName': 'Release'},
        'PC': {'isa': 'XCBuildConfiguration', 'name': 'Release', 'buildSettings': {}},
        'TC': {'isa': 'XCBuildConfiguration', 'name': 'Release', 'buildSettings': {
            'SDKROOT': 'iphoneos', 'IPHONEOS_DEPLOYMENT_TARGET': '26.0', 'PRODUCT_NAME': 'Stub',
            'INFOPLIST_FILE': 'Info.plist', 'TARGETED_DEVICE_FAMILY': '1', 'CODE_SIGN_STYLE': 'Automatic',
            'CODE_SIGN_IDENTITY': 'Apple Development'}},
    }
    numbers = {name: f'{index:024X}' for index, name in enumerate(objects, 1)}

    def link(value):
        if isinstance(value, dict):
            return {key: link(item) for key, item in value.items()}
        if isinstance(value, list):
            return [link(item) for item in value]
        return numbers.get(value, value)

    project = root / 'Stub.xcodeproj'
    project.mkdir(parents=True)
    (project / 'project.pbxproj').write_bytes(plistlib.dumps({
        'archiveVersion': '1', 'classes': {}, 'objectVersion': '56', 'rootObject': numbers['P'],
        'objects': {numbers[name]: link(value) for name, value in objects.items()}}))
    (root / 'main.c').write_text('int main(void) { return 0; }\n')
    (root / 'Info.plist').write_bytes(plistlib.dumps({
        'CFBundleIdentifier': '$(PRODUCT_BUNDLE_IDENTIFIER)', 'CFBundleExecutable': '$(EXECUTABLE_NAME)',
        'CFBundleName': 'Stub', 'CFBundlePackageType': 'APPL', 'CFBundleVersion': '1',
        'CFBundleShortVersionString': '1.0', 'RhoKeychainAccessGroup': f'$(DEVELOPMENT_TEAM).{APP}.shared'}))
    return project


def build(project, output, home, *settings):
    return attempt(XCODEBUILD, 'build', '-project', project, '-target', 'Stub', '-configuration', 'Release',
                   '-sdk', 'iphoneos', '-jobs', '1', f'SYMROOT={output}', f'OBJROOT={output}/obj', *settings, home=home)


def signed_build(project, output, home, target, team_id, *options):
    """Signs a stub with the app's own entitlements and the settings signing.py archives with."""
    return build(project, output, home, f'DEVELOPMENT_TEAM={team_id}', 'APS_ENVIRONMENT=development',
                 f'PRODUCT_BUNDLE_IDENTIFIER={signing.TARGETS[target]}',
                 f'CODE_SIGN_ENTITLEMENTS={IOS}/{target}/{target}.entitlements', *options)


def check_xcode(work):
    version = attempt(XCODEBUILD, '-version')
    major = re.match(rb'Xcode (\d+)', version.stdout)
    require(version.returncode == 0 and major and int(major[1]) >= 26,
            'Xcode 26 or later is required. Open it once, then run: sudo xcode-select -s /Applications/Xcode.app')
    home = work / 'unsigned-home'
    home.mkdir()
    result = build(stub_project(work / 'stub'), work / 'unsigned', home, 'CODE_SIGNING_ALLOWED=NO')
    require(result.returncode == 0, 'Xcode cannot build for iPhone. Open Xcode, accept its license and install '
                                    'the iOS platform in Settings > Components, then rerun.')


def signing_home(home, p12, p12_password, fingerprint, intermediates):
    """A home whose only keychain holds only this identity. Also proves macOS can import the P12."""
    (home / 'Library/Preferences').mkdir(parents=True)
    (home / 'Library/Keychains').mkdir()
    keychain = home / 'signing.keychain-db'
    source = home / 'identity.p12'
    source.write_bytes(p12)
    password = secrets.token_hex(32)
    commands = [f'create-keychain -p {password} "{keychain}"', f'list-keychains -d user -s "{keychain}"',
                f'unlock-keychain -p {password} "{keychain}"', f'set-keychain-settings "{keychain}"',
                f'import "{source}" -k "{keychain}" -P {p12_password} -T {CODESIGN}',
                f'set-key-partition-list -S apple-tool:,apple:,codesign: -s -k {password} "{keychain}"']
    for number, certificate in enumerate(intermediates):
        path = home / f'intermediate-{number}.pem'
        path.write_bytes(certificate)
        commands.append(f'import "{path}" -k "{keychain}"')
    attempt(SECURITY, '-i', data='\n'.join(commands).encode() + b'\n', home=home)
    source.unlink()
    # The commands' effect is what matters: exactly this identity, trusted.
    found = tool('Cannot check the signing identity.', SECURITY, 'find-identity', '-v', '-p', 'codesigning', home=home)
    names = re.findall(rb'\d+\) ([\dA-F]{40}) "([^"]*)"', found)
    require(len(names) == 1 and names[0][0].decode() == fingerprint and names[0][1].startswith(b'Apple Development:'),
            'macOS does not trust the new certificate. Install the current Worldwide Developer Relations '
            'intermediate from apple.com/certificateauthority, then rerun.')
    return home


def prove_offline(project, home, work, team_id, profiles, decoded):
    """Signs both bundles the way the release workflow does: automatic, with no provisioning updates."""
    folder = home / 'Library/Developer/Xcode/UserData/Provisioning Profiles'
    folder.mkdir(parents=True)
    for target, content in profiles.items():
        (folder / (decoded[target]['UUID'] + '.mobileprovision')).write_bytes(content)
    for target in signing.TARGETS:
        output = work / ('offline-' + target)
        result = signed_build(project, output, home, target, team_id)
        require(result.returncode == 0, f'{target}: Xcode did not accept the profile offline. The release workflow '
                                        'would fail the same way.')
        app = output / 'Release-iphoneos/Stub.app'
        tool(f'{target}: invalid signature.', CODESIGN, '--verify', '--strict', app)
        signed = plistlib.loads(tool(f'{target}: unreadable signature.', CODESIGN, '-d', '--entitlements', '-',
                                     '--xml', app))
        require((app / 'embedded.mobileprovision').read_bytes() == profiles[target],
                f'{target}: Xcode chose another profile.')
        signing.validate_claims(target, team_id, plistlib.loads((app / 'Info.plist').read_bytes()), signed,
                                decoded[target], development=True)


def xcode_profiles(apple, team, team_id, work, p12, p12_password, marker):
    print('Xcode will build two tiny apps. It can create or renew managed profiles at Apple.\n'
          'After an interruption, check the developer portal for unexpected certificates before repeating.\n'
          'The key path, Key ID, Issuer ID and team ID will be visible to other processes, not the key or password.')
    require(input('Type XCODE to allow provisioning: ') == 'XCODE', 'Stopped before starting Xcode.')
    check_xcode(work)
    project = work / "stub/Stub.xcodeproj"
    certificate = team.certificate
    # The throwaway homes cannot see intermediates in the login keychain.
    found = attempt(SECURITY, 'find-certificate', '-a', '-p', '-c',
                    'Apple Worldwide Developer Relations Certification Authority').stdout
    intermediates = set(re.findall(b'-----BEGIN CERTIFICATE-----.*?-----END CERTIFICATE-----\n', found, re.S))
    fingerprint = hashlib.sha1(certificate).hexdigest().upper()
    homes = [signing_home(work / name, p12, p12_password, fingerprint, intermediates) for name in ('online', 'offline')]

    profiles = {}
    decoded = {}
    marker.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with marker.open('w') as pending:
        os.fsync(pending.fileno())
    for target in signing.TARGETS:
        output = work / ('managed-' + target)
        result = signed_build(project, output, homes[0], target, team_id, '-allowProvisioningUpdates',
                              '-authenticationKeyPath', apple.path, '-authenticationKeyID', apple.key_id,
                              '-authenticationKeyIssuerID', apple.issuer)
        require(set(development_certificates(apple)) <= set(team.certificates),
                'A new certificate appeared. Stop and check the developer portal.')
        require(result.returncode == 0, f'{target}: Xcode could not provision. Check the team key and Xcode setup.')
        content = (output / 'Release-iphoneos/Stub.app/embedded.mobileprovision').read_bytes()
        profiles[target] = content
        decoded[target] = plistlib.loads(tool('Cannot read a profile.', SECURITY, 'cms', '-D', data=content))
        check_profile(target, team_id, decoded[target], certificate, team.phones)
    marker.unlink()
    prove_offline(project, homes[1], work, team_id, profiles, decoded)
    return profiles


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
        rules = self.get(f'{environment}/deployment-branch-policies')
        allowed = [(rule['name'], rule['type']) for rule in rules['branch_policies']]
        require(rules['total_count'] == 1 and allowed == [('main', 'branch')], 'Allow only branch main.')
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


def reconcile_provisioning(marker):
    if marker.exists():
        require(input('An earlier provisioning attempt stopped. Check the developer portal. '
                      'Type EXPECTED only if you recognize all certificates: ') == 'EXPECTED',
                'Stopped before continuing setup.')
        marker.unlink()


def setup(work):
    marker = Path.home() / 'Library/Application Support/rho-ui-signing/provisioning'
    reconcile_provisioning(marker)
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
    profiles = None
    if '--xcode' not in sys.argv:
        try:
            profiles = existing_profiles(apple, team, team_id)
        except (Failure, OSError, http.client.HTTPException, TypeError, ValueError, LookupError, plistlib.InvalidFileException):
            print('Could not read both managed profiles. Try Xcode below.')
    if not profiles:
        profiles = xcode_profiles(apple, team, team_id, work, p12, p12_password, marker)
    print(f'Will replace all eight secrets in {REPO}, environment {ENVIRONMENT}:')
    for name, meaning in SECRETS.items():
        print(f'  {name}: {meaning}')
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
    for number in (signal.SIGHUP, signal.SIGTERM):
        signal.signal(number, signal.default_int_handler)
    for name in ('SSL_CERT_FILE', 'SSL_CERT_DIR'):
        os.environ.pop(name, None)
    try:
        require(sys.platform == 'darwin' and os.getuid() != 0, 'Run this on the Mac, without sudo.')
        require(sys.flags.isolated and sys.stdin.isatty() and sys.stdout.isatty(),
                'Run the documented command in a Terminal window.')
        require(sys.argv[1:] in ([], ['--xcode']), 'Expected no arguments or --xcode.')
        with tempfile.TemporaryDirectory(prefix='rho-setup-') as work:
            lock = Path.home() / 'Library/Application Support/rho-mobile-signing/lock'
            with lock.open('a') as handle:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                folder = Path(work).resolve()
                try:
                    setup(folder)
                finally:
                    for home in (folder / 'online', folder / 'offline'):
                        keychain = home / 'signing.keychain-db'
                        if keychain.exists():
                            attempt(SECURITY, 'lock-keychain', keychain, home=home)
                            attempt(SECURITY, 'delete-keychain', keychain, home=home)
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
