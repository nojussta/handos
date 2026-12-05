pub mod backup;
pub mod dtc_catalog;
pub mod error;
pub mod ffi;
pub mod fsw_psw;
pub mod kwp_ds2;
pub mod live_data;
pub mod nbt_apps;
pub mod nbt_deploy;
pub mod nbt_evo_aa;
pub mod nettodat;
pub mod presets;
pub mod protocol;
pub mod schema_registry;
pub mod service;
pub mod session;
pub mod transport;
pub mod types;

pub use backup::BackupManager;
pub use dtc_catalog::resolve_dtc_description;
pub use error::{HandosError, Result};
pub use fsw_psw::{parse_sp_daten_defs, FswPswFile, SpDatenParamDef};
pub use kwp_ds2::{kwp_jobs, Ds2Packet, FlowStatus, IsoTpCodec, KlineInit, KwpPacket};
pub use live_data::{DataLogger, TelemetrySample};
pub use nbt_apps::{
    check_nbt_ssh_status, create_pre_session_nbt_backup, create_pre_session_nbt_backup_with_ecu,
    idrive_deck_catalog, list_nbt_session_backups, load_nbt_session_backup,
    prepare_nbt_app_install, prepare_nbt_app_uninstall, validate_app_selection, DisplayResolution,
    HeadUnitTarget, IdriveDeckApp, NbtAppCategory, NbtInstallReport, NbtSessionBackup,
    NbtSshStatus, SshEnablementState, BAVARIAN_SSH_ANDROID_APK_URL, BAVARIAN_SSH_URL,
    DEFAULT_NBT_GATEWAY_IP, ID5_PLUGINS_PATH, ID5_PLUGIN_BACKUPS_PATH, ID5_ROOT_PATH,
    IDRVEDECK_PACKAGES_BASE_URL, IDRVEDECK_RELEASE_URL, IDRVEDECK_REPO_URL,
};
pub use nbt_deploy::{
    check_remote_storage_headroom, deploy_custom_nbt_app_live, deploy_idrive_deck_apps_live,
    download_idrive_deck_package, extract_zip_to_staging, inspect_head_unit,
    uninstall_nbt_apps_live, upload_and_verify, HeadUnitInspection, LiveDeployReport,
    QnxDeployTransport, QnxSshSession, DEFAULT_NBT_EVO_SSH_PASSWORD,
};
pub use nbt_evo_aa::{
    install_nbt_evo_android_auto, run_nbt_evo_preflight, scan_nbt_evo_preflight, HeadUnitSshClient,
    NbtEvoFirmware, NbtEvoInstallReport, NbtEvoPreflight, QnxHeadUnitSshClient, TcpSshProbe,
    DEFAULT_NBT_EVO_HOST, NBT_EVO_MIN_VOLTAGE,
};
pub use nettodat::{CodingParamSchema, EcuCodingSchema, NettodatImage};
pub use presets::{
    builtin_ecu_schemas, builtin_presets, load_presets_from_file, presets_for_chassis,
};
pub use protocol::{DiagnosticFrame, PayloadType, DEFAULT_MHD_WIFI_HOST, DEFAULT_MHD_WIFI_PORT};
pub use schema_registry::{parse_ncsdummy_xml, SchemaRegistry};
pub use service::{ServiceJob, ServiceReport};
pub use session::{HandosSession, MIN_SAFE_CODING_VOLTAGE};
pub use transport::{
    endpoint_uses_hsfz,
    discover_mhd_endpoint, discover_mhd_endpoints, AdapterType, KdcanFraming, KdcanProtocolMode,
    KdcanSerialTransport, MhdWifiTransport, Transport, TransportMode,
};
pub use types::*;
