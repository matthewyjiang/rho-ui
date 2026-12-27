//! The Artifacts part of the Overview tab: each report attached to the PR,
//! under its name, which opens it on the forge. Its Markdown shows as the
//! description does; one of another kind, such as an HTML document, is its
//! name alone.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, link::Link, v_flex};
use gpui_kit::{
    div, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _,
};
use rho_ui_core::{PullRequestArtifact, PullRequestDetail};

use super::{prose, quiet, section, PullRequestSurface};
use crate::design::space;

impl PullRequestSurface {
    /// The artifacts of the PR on screen, whose detail is `detail`.
    pub(super) fn shown_artifacts<'a>(
        &self,
        detail: &PullRequestDetail,
        cx: &'a App,
    ) -> &'a [PullRequestArtifact] {
        let prs = self.prs.read(cx);
        prs.artifacts(&self.at().machine, &detail.summary.id)
    }

    /// The PR's artifacts; `None` if it has none, or they can't be read.
    pub(super) fn artifacts(
        &self,
        detail: &PullRequestDetail,
        cx: &Context<'_, Self>,
    ) -> Option<impl IntoElement> {
        let artifacts = self.shown_artifacts(detail, cx);
        if artifacts.is_empty() {
            return None;
        }
        let artifacts = artifacts.iter().map(|artifact| {
            let of = artifact.commit_oid.as_ref();
            let is_earlier = of.is_some_and(|commit| *commit != detail.summary.head_oid);
            let url = SharedString::from(artifact.url.clone());
            let on_link = self.on_link();
            let name = Link::new("artifact-page")
                .on_click({
                    let url = url.clone();
                    move |event, window, cx| on_link(&url, event, window, cx)
                })
                .text_sm()
                .child(artifact.name.clone());
            v_flex()
                .id(SharedString::from(format!("pull-request-artifact-{url}")))
                .test_support()
                .gap(space::SIBLING)
                .child(
                    h_flex()
                        .gap(space::SIBLING)
                        .child(div().min_w_0().child(name))
                        .children(is_earlier.then(|| quiet("Earlier commit", cx))),
                )
                .children(self.text(&url).map(prose))
        });
        let artifacts = v_flex().gap_4().children(artifacts);
        Some(section("Artifacts", None, artifacts.into_any_element(), cx))
    }
}
