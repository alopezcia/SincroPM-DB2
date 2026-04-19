# ScadaSyncService (Rust SQL Server to DB2)

Un servicio de Windows de alto rendimiento desarrollado en **Rust** diseñado para la sincronización de datos industriales entre un sistema SCADA (SQL Server) y un repositorio histórico centralizado en **IBM DB2**.

El servicio utiliza una arquitectura de **instrucciones distribuidas** a través de un **Linked Server**, minimizando el tráfico de red y garantizando la integridad de los datos.

## 🚀 Características

- **Sincronización Incremental**: Detecta automáticamente el último registro en el destino para solo transferir datos nuevos.
- **Fragmentación Anual Dinámica**: Identifica el año en curso para escribir en tablas rotativas de DB2 (ej: `hist2025`, `hist2026`).
- **Filtrado Inteligente**: Solo procesa señales marcadas con `traspasar = 1` en la tabla maestra de señales.
- **Integración Nativa con Windows**:
  - Corre como un servicio del sistema (SCM).
  - Registra eventos (Info, Warnings, Errors) directamente en el **Visor de Sucesos de Windows**.
- **Configuración Externa**: Archivo `.toml` para gestionar URLs y tiempos sin recompilar.

## 🛠️ Arquitectura Técnica

El servicio actúa como un orquestador asíncrono utilizando el runtime de **Tokio**. En lugar de procesar fila por fila en la memoria de la aplicación, delega la carga pesada al motor de SQL Server mediante una operación `MERGE` atómica sobre un objeto OLE DB (Linked Server).

### Stack Tecnológico
- **Lenguaje:** Rust 1.75+
- **Driver SQL:** `tiberius` (TDS protocol)
- **Logging:** `winlog` + `log` (Windows Event Log)
- **Configuración:** `config-rs` (Serde)

## 📋 Requisitos Previos

1. **SQL Server:** Debe tener configurado un **Linked Server** hacia la DB2.
2. **Tablas en SQL Server:**
   - `signals`: Debe contener `tagname` (PK), `db2_id` (ID en destino) y `traspasar` (bit).
   - `historic`: Tabla de valores con `tagname`, `value` y `fecha_scada`.
3. **Tablas en DB2:** Tablas con nombre `histYYYY` (donde YYYY es el año) con columnas `ID_SENAL`, `VALOR`, `TAG_NAME` y `FECHA_HORA`.

## ⚙️ Instalación y Configuración

1. **Compilar el proyecto:**
   ```bash
   cargo build --release