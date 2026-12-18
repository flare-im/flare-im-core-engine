use crate::domain::media::{AttachmentCandidate, AttachmentPlan};

pub struct PlanAttachmentsRequest {
    pub candidates: Vec<AttachmentCandidate>,
}

pub(crate) fn plan_attachments(request: PlanAttachmentsRequest) -> AttachmentPlan {
    crate::domain::media::plan_attachments(&request.candidates)
}
