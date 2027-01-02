"""What each step starts with: a machine, a browser and a page of its own."""

import re
import shutil
from pathlib import Path

import pytest
from playwright.sync_api import Error, sync_playwright

from network import Network
from page import COMPUTERS, PLAIN_HOST, Page
from rho import ROOT, Machine

LOGS = ROOT / "target/browser-test"

# Mesa's lavapipe, as the headless UI tests, where it is installed. Else
# Chromium draws with its own SwiftShader, which took 80% of a step's CPU time.
# Of several, one for each architecture, Vulkan takes the one that loads.
DRIVERS = ":".join(map(str, Path("/usr/share/vulkan/icd.d").glob("lvp_icd*.json")))
LAVAPIPE = {"VK_DRIVER_FILES": DRIVERS} if DRIVERS else {}


def pytest_addoption(parser):
    parser.addoption("--slice", metavar="N/M", help="run every M-th test, from the N-th on")


def pytest_collection_modifyitems(config, items):
    """Deals the tests out in turn, so CI's jobs stay about even as tests are
    added, and those that take long, such as the sign-ins, are shared."""
    if of := config.getoption("--slice"):
        n, m = map(int, of.split("/"))
        if not 1 <= n <= m:
            raise pytest.UsageError(f"--slice {of}: N goes from 1 to M")
        items[:] = items[n - 1::m]


@pytest.fixture(scope="session")
def chromium():
    with sync_playwright() as playwright:
        yield playwright.chromium


@pytest.fixture
def logs(request):
    folder = LOGS / re.sub(r"\W+", "-", request.node.name).strip("-")
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    return folder


@pytest.fixture
def machine(tmp_path, logs):
    machine = Machine(tmp_path, logs)
    yield machine
    machine.stop()


@pytest.fixture
def daemon(machine):
    return machine.daemon


@pytest.fixture
def computer(request):
    """What the page's browser says it runs on, as `COMPUTERS` names it."""
    return getattr(request, "param", "linux")


@pytest.fixture
def page(request, chromium, computer, machine, logs):
    # Its environment has no display, so its clipboard isn't yours.
    env = {"HOME": str(machine.home), "PATH": "/usr/bin:/bin", **LAVAPIPE}
    # The whole Chromium, as its headless shell refuses every notification.
    # It blocks popups, as yours does and Playwright's doesn't.
    browser = chromium.launch(channel="chromium", env=env,
                              args=["--enable-unsafe-swiftshader", f"--host-resolver-rules=MAP {PLAIN_HOST} 127.0.0.1"],
                              ignore_default_args=["--disable-popup-blocking"])
    context = browser.new_context(**COMPUTERS[computer][-1])
    context.grant_permissions(["clipboard-read", "clipboard-write"])
    page = Page(context, computer)
    request.node.passed = False
    try:
        page.open(machine.url)
        yield page
        if request.node.passed:
            # Still drawing: a page stopped in any other way draws no more.
            page.frame()
            page.check()
    finally:
        (logs / "console.txt").write_text("\n".join(page.console))
        try:
            page.tab.screenshot(path=logs / "page.png", timeout=5000)
        except Error as error:  # A page that hangs has no picture to give.
            (logs / "no-page.txt").write_text(str(error))
        browser.close()


@pytest.fixture
def second_page(request, page, computer, machine, logs):
    """Another tab of the same browser and machine."""
    second = Page(page.context, computer)
    try:
        second.open(machine.url)
        yield second
        if request.node.passed:
            second.check()
    finally:
        (logs / "second-console.txt").write_text("\n".join(second.console))


@pytest.fixture
def network(machine):
    """A way to the machine's server that a step can lose."""
    return Network(machine.url)


@pytest.hookimpl(wrapper=True)
def pytest_runtest_makereport(item, call):
    report = yield
    if call.when == "call":
        item.passed = report.passed
    return report
