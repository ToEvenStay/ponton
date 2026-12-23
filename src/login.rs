//! Ouverture automatique au démarrage de la session.

use objc2_service_management::{SMAppService, SMAppServiceStatus};

pub fn enabled() -> bool {
    // SAFETY: simple lecture d'état.
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

/// Active ou désactive l'ouverture automatique. macOS peut demander à
/// l'utilisateur de confirmer : on ouvre alors les Réglages au bon endroit.
pub fn toggle() -> Result<(), String> {
    // SAFETY: appels sans argument, depuis le thread principal.
    unsafe {
        let service = SMAppService::mainAppService();
        let result = if service.status() == SMAppServiceStatus::Enabled {
            service.unregisterAndReturnError()
        } else {
            service.registerAndReturnError()
        };
        if service.status() == SMAppServiceStatus::RequiresApproval {
            SMAppService::openSystemSettingsLoginItems();
            return Ok(());
        }
        result.map_err(|e| e.localizedDescription().to_string())
    }
}
