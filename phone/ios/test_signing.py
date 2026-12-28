"""Synthetic TestFlight gate and signature checks. No signing tools or credentials."""

import os
import plistlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from signing import Failure, cleanup, distribute, mode, validate_claims, validate_settings


class Gate(unittest.TestCase):
    manual = dict(GITHUB_REPOSITORY='matthewyjiang/rho-ui', GITHUB_REF='refs/heads/main',
                  GITHUB_REF_PROTECTED='true', GITHUB_EVENT_NAME='workflow_dispatch', ENABLED='true', UPLOAD='false')
    tag = dict(manual, GITHUB_EVENT_NAME='push', GITHUB_REF='refs/tags/v1.2.3', GITHUB_SHA='HEAD')

    def test_no_environment(self):
        for event in ('push', 'pull_request', 'pull_request_target', 'workflow_run'):
            self.assertEqual(mode(dict(self.manual, GITHUB_EVENT_NAME=event)), 'skip')
        for env in (self.manual, self.tag):
            self.assertEqual(mode(dict(env, GITHUB_REPOSITORY='fork/rho-ui')), 'skip')
        for change in [dict(ENABLED=''), dict(ENABLED='false'), dict(GITHUB_REF='refs/tags/v1.2.3-test.1')]:
            self.assertEqual(mode(dict(self.tag, **change)), 'skip')

    def test_manual(self):
        self.assertEqual(mode(self.manual), 'export')
        self.assertEqual(mode(dict(self.manual, UPLOAD='true')), 'upload')
        for change in [dict(GITHUB_REF_PROTECTED='false'), dict(GITHUB_REF='refs/tags/v1.2.3'),
                       dict(GITHUB_REF='refs/heads/other'), dict(UPLOAD=''), dict(ENABLED='')]:
            with self.subTest(change=change), self.assertRaises(Failure):
                mode(dict(self.manual, **change))

    def test_release(self):
        with patch('signing.run') as git:
            self.assertEqual(mode(self.tag), 'upload')
            git.side_effect = Failure('not on main')
            with self.assertRaises(Failure):
                mode(self.tag)


class Distribution(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)
        key = self.work / 'fixture.p8'
        key.write_bytes(b'fixture')
        env = patch.dict(os.environ, Gate.manual, clear=True, UPLOAD='true', DEVELOPMENT_TEAM='fixture',
                         ASC_KEY_ID='KEY', ASC_ISSUER_ID='issuer', ASC_KEY_PATH=str(key))
        env.start()
        self.addCleanup(env.stop)
        self.ipa = self.work / 'export/rho.ipa'
        self.events = []

    def tool(self, reason, command, *args, cwd=None):
        self.events.append(command)
        if command == 'xcodebuild':
            options = plistlib.loads(args[args.index('-exportOptionsPlist') + 1].read_bytes())
            self.assertEqual(options['destination'], 'export')
            self.assertTrue(options['testFlightInternalTestingOnly'])
            self.ipa.parent.mkdir()
            self.ipa.write_bytes(b'one export')
        elif command == 'ditto':
            self.assertEqual(args[-2], self.ipa)
            (args[-1] / 'Payload/rho.app').mkdir(parents=True)
        elif command == 'xcrun':
            self.assertEqual(args, ('altool', '--upload-app', '-f', self.ipa, '-t', 'ios',
                                    '--api-key', 'KEY', '--api-issuer', 'issuer', '--wait'))
            self.assertEqual(self.ipa.read_bytes(), b'one export')
            self.assertEqual((cwd / 'private_keys/AuthKey_KEY.p8').read_bytes(), b'fixture')
        else:
            self.fail('unexpected command')

    def check(self, app, team, development):
        self.assertEqual(app, self.work / 'unpacked/Payload/rho.app')
        self.assertFalse(development)
        self.events.append('verified')

    def test_upload_verified_bytes_once(self):
        with patch('signing.run', self.tool), patch('signing.verify', self.check):
            distribute(self.work)
        self.assertEqual(self.events, ['xcodebuild', 'ditto', 'verified', 'xcrun'])

    def test_manual_export_never_uploads(self):
        with patch.dict(os.environ, Gate.manual), patch('signing.run', self.tool), patch('signing.verify', self.check):
            distribute(self.work)
        self.assertEqual(self.events, ['xcodebuild', 'ditto', 'verified'])

    def test_bad_signature_blocks_delivery(self):
        with patch('signing.run', self.tool), patch('signing.verify', side_effect=Failure('signature')):
            with self.assertRaisesRegex(Failure, 'signature'):
                distribute(self.work)
        self.assertNotIn('xcrun', self.events)

    def test_changed_bytes(self):
        self.reject_change(lambda: self.ipa.write_bytes(b'not export'))

    def test_missing_ipa(self):
        self.reject_change(self.ipa.unlink)

    def test_ambiguous_ipa(self):
        self.reject_change(lambda: self.ipa.with_name('other.ipa').touch())

    def reject_change(self, mutate):
        with patch('signing.run', self.tool), patch('signing.verify', lambda *a, **kw: mutate()):
            with self.assertRaises(Failure):
                distribute(self.work)
        self.assertNotIn('xcrun', self.events)

class Signing(unittest.TestCase):
    def test_cleanup_owns_only_a_fresh_profile_directory(self):
        with tempfile.TemporaryDirectory() as root, patch.dict('os.environ', HOME=root):
            profiles = Path(root) / 'Library/Developer/Xcode/UserData/Provisioning Profiles'
            profiles.mkdir(parents=True)
            work = Path(root) / 'rho-signing'
            work.mkdir()
            existing = profiles / 'existing.mobileprovision'
            existing.touch()
            cleanup(work)
            self.assertTrue(existing.exists())
            existing.unlink()
            work.mkdir()
            (work / 'owns-profiles').touch()
            (profiles / 'supplied.mobileprovision').touch()
            (profiles / 'downloaded.mobileprovision').touch()
            cleanup(work)
            cleanup(work)
            self.assertFalse(list(profiles.glob('*.mobileprovision')))

    def test_both_release_targets_required(self):
        common = dict(CONFIGURATION='Release', PLATFORM_NAME='iphoneos', DEVELOPMENT_TEAM='fixture',
                      CODE_SIGN_STYLE='Automatic', CODE_SIGNING_ALLOWED='YES')
        app = dict(common, PRODUCT_BUNDLE_IDENTIFIER='com.matthewyjiang.rho',
                   CODE_SIGN_ENTITLEMENTS='Rho/Rho.entitlements', APS_ENVIRONMENT='development')
        extension = dict(common, PRODUCT_BUNDLE_IDENTIFIER='com.matthewyjiang.rho.notifications',
                         CODE_SIGN_ENTITLEMENTS='RhoNotifications/RhoNotifications.entitlements')
        rows = [dict(target='Rho', buildSettings=app), dict(target='RhoNotifications', buildSettings=extension)]
        validate_settings(rows, 'fixture')
        with self.assertRaises(Failure):
            validate_settings(rows[:1], 'fixture')
        extension['CODE_SIGNING_ALLOWED'] = 'NO'
        with self.assertRaises(Failure):
            validate_settings(rows, 'fixture')

    def test_stage_specific_claims_and_profile_authorization(self):
        shared = 'fixture.com.matthewyjiang.rho.shared'
        for development in (True, False):
            for target, suffix in [('Rho', ''), ('RhoNotifications', '.notifications')]:
                bundle = 'com.matthewyjiang.rho' + suffix
                own = 'fixture.' + bundle
                info = dict(CFBundleIdentifier=bundle, RhoKeychainAccessGroup=shared)
                signed = {'application-identifier': own, 'com.apple.developer.team-identifier': 'fixture',
                          'get-task-allow': development, 'keychain-access-groups': [own, shared]}
                if not suffix:
                    signed['aps-environment'] = 'development' if development else 'production'
                allowed = {**signed, 'keychain-access-groups': ['fixture.*']}
                profile = dict(TeamIdentifier=['fixture'], ApplicationIdentifierPrefix=['fixture'], Entitlements=allowed)
                args = target, 'fixture', info, signed, profile, development
                validate_claims(*args)
                invalid = [(signed, 'application-identifier', None), (profile, 'Entitlements', None),
                           (allowed, 'application-identifier', 'wrong'), (allowed, 'keychain-access-groups', None),
                           (info, 'CFBundleIdentifier', 'wrong'), (info, 'RhoKeychainAccessGroup', 'wrong'),
                           (profile, 'ApplicationIdentifierPrefix', ['other']), (allowed, 'keychain-access-groups', [own]),
                           (signed, 'keychain-access-groups', [shared, own]), (signed, 'keychain-access-groups', [own]),
                           (signed, 'get-task-allow', not development)]
                if not suffix:
                    for claims in (signed, allowed):
                        invalid.append((claims, 'aps-environment', 'production' if development else 'development'))
                        invalid.append((claims, 'aps-environment', None))
                for claims, key, bad in invalid:
                    old = claims.pop(key)
                    if bad is not None:
                        claims[key] = bad
                    with self.subTest(target=target, key=key, development=development), self.assertRaises(Failure) as error:
                        validate_claims(*args)
                    self.assertNotIn('fixture', str(error.exception))
                    claims[key] = old


if __name__ == '__main__':
    unittest.main()
