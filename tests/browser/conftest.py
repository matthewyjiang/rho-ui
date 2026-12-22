"""What each step starts with: a machine, a browser and a page of its own."""

import re
import shutil

import pytest
from playwright.sync_api import Error, sync_playwright

from page import Page
from rho import ROOT, Machine

LOGS = ROOT / "target/browser-test"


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
    env = {"HOME": str(machine.home), "PATH": "/usr/bin:/bin"}
    browser = chromium.launch(env=env, args=["--enable-unsafe-swiftshader"])
    page = Page(browser, computer)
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


@pytest.hookimpl(wrapper=True)
def pytest_runtest_makereport(item, call):
    report = yield
    if call.when == "call":
        item.passed = report.passed
    return report
