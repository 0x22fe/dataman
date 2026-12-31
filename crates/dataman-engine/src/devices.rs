//! `dataman devices`: list mounted volumes and record the operation.

use dataman_model::{OperationCommand, OperationSource, OperationStatus};
use dataman_platform::{DeviceInfo, FileSystem};
use dataman_store::{DeviceRow, OperationFinish, OperationProgress, OperationStart, Store};
use serde::Serialize;

use crate::error::EngineError;

/// Result of listing devices.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceReport {
    /// Devices found on this computer.
    pub devices: Vec<DeviceLine>,
    /// Journal operation number, if it was recorded.
    pub operation_id: Option<i64>,
}

/// One device in a [`DeviceReport`].
#[derive(Debug, Clone, Serialize)]
pub struct DeviceLine {
    /// Stable key.
    pub stable_key: String,
    /// Label, if any.
    pub label: Option<String>,
    /// Class name.
    pub class: String,
    /// Filesystem type.
    pub fs_type: String,
    /// Mount path for display.
    pub mount_path: String,
    /// Total bytes, if known.
    pub total_bytes: Option<u64>,
    /// Free bytes, if known.
    pub free_bytes: Option<u64>,
}

/// List devices, store them in the catalog, and record the operation.
///
/// # Errors
///
/// Returns [`EngineError`] when devices cannot be listed or the catalog cannot
/// be written.
pub fn list_devices(
    store: &Store,
    fs: &dyn FileSystem,
    source: OperationSource,
    app_version: &str,
) -> Result<DeviceReport, EngineError> {
    let settings = serde_json::json!({ "command": "devices" }).to_string();
    let operation_id = start_read_only(
        store,
        OperationCommand::Devices,
        source,
        &settings,
        app_version,
    );
    let devices = fs.list_devices()?;
    if let Ok(catalog) = store.catalog() {
        for device in &devices {
            catalog.write(dataman_store::CatalogWrite::UpsertDevice(device_row(
                device,
            )?))?;
        }
        catalog.flush()?;
    }
    let report = DeviceReport {
        devices: devices.iter().map(device_line).collect(),
        operation_id,
    };
    finish_read_only(
        store,
        operation_id,
        OperationStatus::Finished,
        i64::try_from(report.devices.len()).unwrap_or(0),
        serde_json::to_string(&report)?,
    );
    Ok(report)
}

fn device_row(device: &DeviceInfo) -> Result<DeviceRow, EngineError> {
    Ok(DeviceRow {
        stable_key: device.stable_key.clone(),
        label: device.label.clone(),
        class: device.class,
        fs_type: device.fs_type.clone(),
        mount_path: dataman_model::StoredPath::from_path(&device.mount_path)?,
        capabilities: device.capabilities,
        total_bytes: device
            .total_bytes
            .and_then(|value| i64::try_from(value).ok()),
        free_bytes: device
            .free_bytes
            .and_then(|value| i64::try_from(value).ok()),
    })
}

fn device_line(device: &DeviceInfo) -> DeviceLine {
    DeviceLine {
        stable_key: device.stable_key.clone(),
        label: device.label.clone(),
        class: format!("{:?}", device.class).to_ascii_lowercase(),
        fs_type: device.fs_type.clone(),
        mount_path: device.mount_path.display().to_string(),
        total_bytes: device.total_bytes,
        free_bytes: device.free_bytes,
    }
}

pub(crate) fn start_read_only(
    store: &Store,
    command: OperationCommand,
    source: OperationSource,
    settings_json: &str,
    app_version: &str,
) -> Option<i64> {
    start_read_only_resume(store, command, source, settings_json, app_version, None)
}

pub(crate) fn start_read_only_resume(
    store: &Store,
    command: OperationCommand,
    source: OperationSource,
    settings_json: &str,
    app_version: &str,
    resumes_id: Option<i64>,
) -> Option<i64> {
    match store.journal().start_operation(OperationStart {
        command,
        source,
        mcp_access: None,
        parent_id: None,
        resumes_id,
        undoes_id: None,
        plan_id: None,
        settings_json: settings_json.to_string(),
        app_version: app_version.to_string(),
    }) {
        Ok(id) => Some(id),
        Err(error) => {
            tracing::warn!("journal could not record this read-only command: {error}");
            None
        }
    }
}

pub(crate) fn finish_read_only(
    store: &Store,
    operation_id: Option<i64>,
    status: OperationStatus,
    files_seen: i64,
    result_json: String,
) {
    finish_read_only_full(
        store,
        operation_id,
        status,
        OperationProgress {
            files_seen,
            ..OperationProgress::default()
        },
        result_json,
        None,
    );
}

pub(crate) fn finish_read_only_full(
    store: &Store,
    operation_id: Option<i64>,
    status: OperationStatus,
    progress: OperationProgress,
    result_json: String,
    error_message: Option<String>,
) {
    let Some(id) = operation_id else {
        return;
    };
    if let Err(error) = store.journal().finish_operation(
        id,
        OperationFinish {
            status,
            progress,
            result_json: Some(result_json),
            previous_json: None,
            error_code: None,
            error_message,
            active_ms: None,
        },
    ) {
        tracing::warn!("journal could not finish operation {id}: {error}");
    }
}
