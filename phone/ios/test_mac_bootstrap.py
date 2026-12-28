"""No network, keychain, or credentials."""

import base64
import datetime
import plistlib
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

import mac_bootstrap as setup


class Bootstrap(unittest.TestCase):
    def test_only_main_can_deploy(self):
        with patch('shutil.which', return_value='gh'):
            github = setup.GitHub()
        repo = 'repos/' + setup.REPO
        env = repo + '/environments/ios-signing'
        rules = [{'name': 'main', 'type': 'branch'}]
        config = {'deployment_branch_policy': {'protected_branches': False, 'custom_branch_policies': True}}
        github.get = {
            'user': {'login': setup.OWNER}, repo: {'full_name': setup.REPO, 'fork': False, 'permissions': {'admin': True}},
            repo + '/branches/main': {'protected': True}, env: config,
            env + '/deployment-branch-policies': {'total_count': 1, 'branch_policies': rules},
        }.__getitem__
        github.names = Mock(return_value=set())
        github.check()
        rules[0]['type'] = 'tag'
        with self.assertRaises(setup.Failure):
            github.check()

    def test_profiles_must_cover_both_targets_and_existing_identity(self):
        apple = Mock()
        team = SimpleNamespace(certificate=b'ours', phones={'phone'})
        rows = []
        for bundle in [setup.APP, setup.NSE]:
            claims = {'application-identifier': 'fixture.' + bundle, 'com.apple.developer.team-identifier': 'fixture',
                      'get-task-allow': True, 'aps-environment': 'development', 'keychain-access-groups': ['fixture.*']}
            profile = dict(Name="iOS Team Provisioning Profile: " + bundle, Entitlements=claims, ApplicationIdentifierPrefix=['fixture'], TeamIdentifier=['fixture'],
                           DeveloperCertificates=[b'ours'], ProvisionedDevices=['phone'], UUID='abcd',
                           ExpirationDate=datetime.datetime.max)
            rows.append({'attributes': {'profileContent': base64.b64encode(plistlib.dumps(profile)),
                                        'expirationDate': 'later'}})
        apple.list.return_value = rows
        with patch('mac_bootstrap.tool', side_effect=lambda *args, data: data):
            self.assertEqual(set(setup.existing_profiles(apple, team, 'fixture')), {'Rho', 'RhoNotifications'})
            team.certificate = b'other'
            with self.assertRaises(setup.Failure):
                setup.existing_profiles(apple, team, 'fixture')
            team.certificate = b'ours'
            rows.pop()
            with self.assertRaises(setup.Failure):
                setup.existing_profiles(apple, team, 'fixture')

    def test_no_provisioning_without_consent(self):
        with patch('builtins.input', return_value=''), patch('mac_bootstrap.check_xcode') as xcode:
            with self.assertRaises(setup.Failure):
                setup.xcode_profiles(None, None, None, None, None, None, None)
            xcode.assert_not_called()

    def test_interrupted_store_replaces_every_value_over_stdin(self):
        with patch('shutil.which', return_value='gh'):
            github = setup.GitHub()
        stored = {}
        github.check = lambda: set(stored)

        def write(reason, *args, data):
            self.assertEqual(args, ('gh', 'secret', 'set', args[3], '-R', 'matthewyjiang/rho-ui', '--env', 'ios-signing'))
            stored[args[3]] = data
            if len(stored) == 3 and data == b'old':
                raise setup.Failure('interrupted')

        with patch('mac_bootstrap.tool', side_effect=write):
            with self.assertRaises(setup.Failure):
                github.store(dict.fromkeys(setup.SECRETS, b'old'))
            github.store(dict.fromkeys(setup.SECRETS, b'new'))
        self.assertEqual(len(stored), 8)
        self.assertEqual(set(stored.values()), {b'new'})

    def test_interrupted_provisioning_requires_reconciliation_before_retry(self):
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / 'provisioning'
            marker.touch()
            with patch('builtins.input', return_value=''), self.assertRaises(setup.Failure):
                setup.reconcile_provisioning(marker)
            self.assertTrue(marker.exists())
            with patch('builtins.input', return_value='EXPECTED'):
                setup.reconcile_provisioning(marker)
            self.assertFalse(marker.exists())
