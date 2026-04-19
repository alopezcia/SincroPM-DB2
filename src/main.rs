use anyhow::Result;
use config::{Config, File};
use log::{error, info};
use serde::Deserialize;
use std::ffi::OsString;
use std::time::Duration;
use tiberius::{Client, Config as DbConfig};
use tokio::net::TcpStream;
use tokio_util::compat::TokioAsyncReadCompatExt; // Puente necesario
use windows_service::{
    define_windows_service,
    service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
};
use chrono::Datelike; // Para obtener el año actual

// --- ESTRUCTURA DE CONFIGURACIÓN ---
#[derive(Debug, Deserialize, Clone)]
pub struct Settings {
    pub sql_server_url: String,
    pub sync_interval_secs: u64,
    pub linked_server_path: String,
}

impl Settings {
    pub fn new() -> Result<Self, config::ConfigError> {
        let s = Config::builder()
            .add_source(File::with_name("service_settings"))
            .build()?;
        s.try_deserialize()
    }
}

// --- PUNTO DE ENTRADA DEL SERVICIO ---
define_windows_service!(ffi_service_main, my_service_main);

fn main() -> Result<(), windows_service::Error> {
    service_dispatcher::start("ScadaSyncService", ffi_service_main)?;
    Ok(())
}

fn my_service_main(_arguments: Vec<OsString>) {
    // Inicialización del log (winlog 0.2.6 solo toma 1 argumento)
    if let Err(e) = winlog::init("ScadaSyncService") {
        eprintln!("Error inicializando log de Windows: {}", e);
    }

    info!("Servicio ScadaSync cargado.");

    let settings = match Settings::new() {
        Ok(s) => s,
        Err(e) => {
            error!("Error cargando configuración: {}", e);
            return;
        }
    };

    // Canal MPSC para permitir FnMut en el event_handler
    let (shutdown_tx, shutdown_rx) = std::sync::mpsc::channel();

    let event_handler = move |control_event| -> ServiceControlHandlerResult {
        match control_event {
            ServiceControl::Stop => {
                let _ = shutdown_tx.send(());
                ServiceControlHandlerResult::NoError
            }
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };

    let status_handle = service_control_handler::register("ScadaSyncService", event_handler).unwrap();

    // Notificar que el servicio está en ejecución
    status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    }).unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        loop {
            // Verificar si hay señal de parada
            if let Ok(_) = shutdown_rx.try_recv() {
                info!("Señal de parada recibida. Cerrando...");
                break;
            }

            // Ejecutar lógica de sincronización
            if let Err(e) = run_sync_logic(&settings).await {
                error!("Fallo en ciclo de sincronización: {}", e);
            }

            // Espera asíncrona definida en el .toml
            tokio::time::sleep(Duration::from_secs(settings.sync_interval_secs)).await;
        }
    });

    // Notificar que el servicio se ha detenido
    status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    }).unwrap();
}

// --- LÓGICA DE BASE DE DATOS ---

async fn run_sync_logic(settings: &Settings) -> Result<()> {
    let config = DbConfig::from_ado_string(&settings.sql_server_url)?;
    let tcp = TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;

    let mut client = Client::connect(config, tcp.compat()).await?;

    // 1. Determinar el año actual para la tabla de DB2 (ej. hist2026)
    let current_year = chrono::Local::now().year();
    
    // 2. Construir la ruta de la tabla destino dinámicamente
    // settings.linked_server_path ahora debe ser el prefijo, ej: "[DB2_LINK].[BIBL].[ESQ]"
    let full_db2_path = format!("{}.hist{}", settings.linked_server_path, current_year);

    // 3. Consulta SQL mejorada:
    // - Filtra por signals.traspasar = 1
    // - Busca la última fecha en la tabla del año correspondiente en DB2
    let sql_query = format!(
        "DECLARE @UltimaFecha DATETIME;
         
         -- Buscar el último registro en la tabla anual de DB2
         EXEC sp_executesql N'SELECT @out = MAX(FECHA_HORA) FROM {dest}', 
            N'@out DATETIME OUTPUT', @out = @UltimaFecha OUTPUT;
         
         SET @UltimaFecha = ISNULL(@UltimaFecha, '1900-01-01');

         -- Sincronizar solo señales activas (traspasar = 1) e históricas nuevas
         MERGE {dest} AS target
         USING (
             SELECT s.db2_id, h.value, s.tagname, h.fecha_scada 
             FROM historic AS h
             INNER JOIN signals AS s ON h.tagname = s.tagname
             WHERE s.traspasar = 1 
               AND h.fecha_scada > @UltimaFecha
         ) AS source
         ON (target.ID_SENAL = source.db2_id AND target.FECHA_HORA = source.fecha_scada)
         WHEN NOT MATCHED THEN
             INSERT (ID_SENAL, VALOR, TAG_NAME, FECHA_HORA)
             VALUES (source.db2_id, source.value, source.tagname, source.fecha_scada);",
        dest = full_db2_path
    );

    // Ejecutamos y capturamos el resultado
    let result = client.execute(sql_query, &[]).await?;

    // .rows_affected() devuelve un slice con los resultados de cada instrucción del script
    // En nuestro caso, la instrucción MERGE es la principal.
    if let Some(&filas) = result.rows_affected().first() {
        if filas > 0 {
            info!("Sincronización exitosa: {} registros procesados en DB2.", filas);
        } else {
            // Esto es útil para saber que el servicio está vivo pero no había datos nuevos
            info!("Ciclo completado: No había datos nuevos para sincronizar.");
        }
    }    
    Ok(())
}