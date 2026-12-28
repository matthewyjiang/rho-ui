"""No network, keychain, or credentials."""

import base64
import datetime
import plistlib
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

import mac_bootstrap as setup


class Bootstrap(unittest.TestCase):
    def test_environment_must_require_owner_even_for_tags(self):
        with patch('shutil.which', return_value='gh'):
            github = setup.GitHub()
        repo = 'repos/' + setup.REPO
        env = repo + '/environments/ios-signing'
        rules = [{'name': 'main', 'type': 'branch'}, {'name': 'v*', 'type': 'tag'}]
        review = {'type': 'required_reviewers', 'reviewers': [{'reviewer': {'login': setup.OWNER}}]}
        config = {'deployment_branch_policy': {'protected_branches': False, 'custom_branch_policies': True},
                  'protection_rules': [review]}
        github.get = {
            'user': {'login': setup.OWNER}, repo: {'full_name': setup.REPO, 'fork': False, 'permissions': {'admin': True}},
            repo + '/branches/main': {'protected': True}, env: config,
            env + '/deployment-branch-policies': {'total_count': 2, 'branch_policies': rules},
        }.__getitem__
        github.names = Mock(return_value=set())
        github.check()
        rules[1]['type'] = 'branch'
        with self.assertRaises(setup.Failure):
            github.check()
        rules[1]['type'] = 'tag'
        review["prevent_self_review"] = True
        with self.assertRaises(setup.Failure):
            github.check()
        review["prevent_self_review"] = False
        config['protection_rules'] = []
        with self.assertRaises(setup.Failure):
            github.check()

    def test_profiles_must_cover_both_targets_and_existing_identity(self):
        apple = Mock()
        team = SimpleNamespace(certificate=b'ours', phones={'phone'})
        rows = []
        for bundle in [setup.APP, setup.NSE]:
            claims = {'application-identifier': 'fixture.' + bundle, 'com.apple.developer.team-identifier': 'fixture',
                      'get-task-allow': True, 'aps-environment': 'development', 'keychain-access-groups': ['fixture.*']}
            profile = dict(Entitlements=claims, ApplicationIdentifierPrefix=['fixture'], TeamIdentifier=['fixture'],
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
