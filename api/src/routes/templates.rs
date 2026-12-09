use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};
use common::{
    auth::AuthClaims,
    id::TemplateId,
    template::{CreateTemplateRequest, NodeTemplate, UpdateTemplateRequest},
};
use garde::Validate;
use uuid::Uuid;

use crate::{
    auth::permissions::{
        is_admin, or_missing, or_missing_row, require_resource_owner, subject_scope,
    },
    error::ApiError,
    routes::own_mentions::name_own,
    state::AppState,
};

/// Fill the templates' names (#426, slice 3): the caller's own People
/// only (`routes::own_mentions`), so an admin reading someone else's
/// template is told no name of that account's.
async fn named(
    state: &AppState,
    reader: &str,
    templates: &mut [NodeTemplate],
) -> Result<(), ApiError> {
    name_own(
        state,
        reader,
        templates,
        |t| t.body.as_str(),
        |t, names| t.mentions = names,
    )
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_templates).post(create_template))
        .route(
            "/{id}",
            get(get_template)
                .put(update_template)
                .delete(delete_template),
        )
        .route("/{id}/set-default", put(set_default_template))
}

async fn list_templates(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<NodeTemplate>>, ApiError> {
    // SECURITY: scope to the caller's own templates; admins (None) see all.
    let subject = subject_scope(&claims);
    let mut templates = state.templates.list(subject).await?;
    named(&state, &claims.sub, &mut templates).await?;
    Ok(Json(templates))
}

/// What a template that isn't there, or isn't the caller's, is called.
const TEMPLATE: &str = "template";

/// SECURITY (#426, slice 3): a template is **written** by its owner alone,
/// with no admin bypass, as People and captures are. A template's text
/// may hold mentions of people, and a node made from it is its creator's
/// save, which makes the creator's own mentions real. An admin who could
/// edit someone's template could plant a token with the id of that
/// account's person; the owner's next node would make it real, and the
/// admin (who may open every node) would then be told the name. An
/// admin still reads every template (`get`, `list`), and is told a plain
/// 403 on a write, since they can see it; anyone else, the same 404 as a
/// missing one.
fn write_check(claims: &AuthClaims, template: &NodeTemplate) -> Result<(), ApiError> {
    let theirs = if claims.sub == template.created_by {
        Ok(())
    } else {
        Err(ApiError::Forbidden("access denied".to_string()))
    };
    or_missing(theirs, is_admin(claims), TEMPLATE)
}

async fn get_template(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<NodeTemplate>, ApiError> {
    let mut template = state
        .templates
        .get(TemplateId(id))
        .await
        .map_err(or_missing_row(TEMPLATE))?;
    // A template is seen by its owner only: anyone else's reads as missing.
    or_missing(
        require_resource_owner(&claims, &template.created_by),
        false,
        TEMPLATE,
    )?;
    named(&state, &claims.sub, std::slice::from_mut(&mut template)).await?;
    Ok(Json(template))
}

async fn create_template(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(req): Json<CreateTemplateRequest>,
) -> Result<(StatusCode, Json<NodeTemplate>), ApiError> {
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    let mut template = state.templates.create(&claims.sub, req).await?;
    named(&state, &claims.sub, std::slice::from_mut(&mut template)).await?;
    Ok((StatusCode::CREATED, Json(template)))
}

async fn update_template(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateTemplateRequest>,
) -> Result<Json<NodeTemplate>, ApiError> {
    let existing = state
        .templates
        .get(TemplateId(id))
        .await
        .map_err(or_missing_row(TEMPLATE))?;
    write_check(&claims, &existing)?;
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    let mut template = state.templates.update(TemplateId(id), req).await?;
    named(&state, &claims.sub, std::slice::from_mut(&mut template)).await?;
    Ok(Json(template))
}

async fn delete_template(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let existing = state
        .templates
        .get(TemplateId(id))
        .await
        .map_err(or_missing_row(TEMPLATE))?;
    write_check(&claims, &existing)?;
    state.templates.delete(TemplateId(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Toggle the `is_default` flag for the given template.
///
/// Only the template's creator may change its default status.  Calling this
/// when the template is already the default will clear the flag (toggle off).
/// Calling it when it is not the default will set it and clear any sibling
/// default for the same `(created_by, node_type)` pair.
async fn set_default_template(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<NodeTemplate>, ApiError> {
    let mut template = state
        .templates
        .set_default(TemplateId(id), &claims.sub)
        .await
        .map_err(or_missing_row(TEMPLATE))?;
    named(&state, &claims.sub, std::slice::from_mut(&mut template)).await?;
    Ok(Json(template))
}
