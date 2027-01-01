//! Small shared helpers for L4 AI workers.

use std::sync::Arc;

use nokt_ai::error::AiError;
use nokt_ai::secrets::AiSecretError;
use nokt_ai::transport::CancelFn;

use crate::decode_queue::CancellationToken;

pub(crate) fn secret_ai_error(err: AiSecretError) -> AiError {
    AiError::CredentialStore(err.to_string())
}

pub(crate) fn cancel_fn(token: &CancellationToken) -> CancelFn {
    let token = token.clone();
    Arc::new(move || token.is_cancelled())
}

/// Localizes synchronous AI action errors for phase/notice display.
pub(crate) fn localize_action_error(err: &crate::ai::types::AiActionError, zh: bool) -> String {
    use crate::ai::types::AiActionError;
    match err {
        AiActionError::NoActivePhoto => {
            if zh {
                "请先打开一张照片。".into()
            } else {
                "Open a photo first.".into()
            }
        }
        AiActionError::NotConfigured => {
            if zh {
                "尚未配置 AI 引擎，请先完成设置。".into()
            } else {
                "AI is not configured yet; open settings first.".into()
            }
        }
        AiActionError::NoProfile => {
            if zh {
                "请选择或新建一个 AI 连接配置。".into()
            } else {
                "Select or create an AI connection profile.".into()
            }
        }
        AiActionError::NoModel => {
            if zh {
                "请先选择一个模型。".into()
            } else {
                "Select a model first.".into()
            }
        }
        AiActionError::MissingSecret => {
            if zh {
                "缺少该连接所需的密钥。".into()
            } else {
                "Missing credential for this connection.".into()
            }
        }
        AiActionError::Endpoint(detail) => detail.clone(),
        AiActionError::InteractiveGestureActive => {
            if zh {
                "请先结束当前拖动或裁剪手势。".into()
            } else {
                "Finish the current drag or crop gesture first.".into()
            }
        }
        AiActionError::EmptyInstruction => {
            if zh {
                "请输入指令或选择快捷动作。".into()
            } else {
                "Enter an instruction or choose a quick action.".into()
            }
        }
        AiActionError::InstructionTooLong => {
            if zh {
                "指令不能超过 4000 个字符。".into()
            } else {
                "Instruction exceeds 4000 characters.".into()
            }
        }
        AiActionError::FollowUpChoiceRequired => {
            if zh {
                "请选择继续当前提案或从已提交版本重新开始。".into()
            } else {
                "Choose whether to continue the current proposal or restart from committed edits."
                    .into()
            }
        }
        AiActionError::RemoteVisionConfirmationRequired => {
            if zh {
                "首次向远程端点发送图像前需要确认。".into()
            } else {
                "Confirm sending an image to this remote endpoint first.".into()
            }
        }
        AiActionError::VisionUnsupported => {
            if zh {
                "当前模型不支持视觉输入，请改用仅数据模式。".into()
            } else {
                "This model does not support vision; use telemetry-only mode.".into()
            }
        }
        AiActionError::TextUnsupported => {
            if zh {
                "当前模型不支持文本对话。".into()
            } else {
                "This model does not support text chat.".into()
            }
        }
        AiActionError::NoActiveProposal => {
            if zh {
                "当前没有可操作的 AI 提案。".into()
            } else {
                "There is no active AI proposal.".into()
            }
        }
        AiActionError::ProposalStale => {
            if zh {
                "该提案已过期，只能查看摘要。".into()
            } else {
                "This proposal is stale and can only be summarized.".into()
            }
        }
        AiActionError::PreviewDisabled => {
            if zh {
                "请先开启 AI 预览再应用。".into()
            } else {
                "Enable AI preview before applying.".into()
            }
        }
        AiActionError::InvalidArgument(detail) => {
            if zh {
                format!("参数无效：{detail}")
            } else {
                format!("Invalid argument: {detail}")
            }
        }
        AiActionError::SourceNotReady => {
            if zh {
                "图像源尚未就绪。".into()
            } else {
                "Source image is not ready.".into()
            }
        }
    }
}
