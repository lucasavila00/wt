use wt_control_protocol::WorldId;

pub trait PaneObservationStore {
    fn pane_observations(
        &self,
        world_id: WorldId,
    ) -> Result<Vec<wt_observation::PaneObservationSnapshot>, String>;
    fn activate_world(&self, world_id: WorldId) -> Result<(), String>;
    fn deactivate_world(&self, world_id: WorldId) -> Result<(), String>;
}

impl PaneObservationStore for wt_observation::Gateway {
    fn pane_observations(
        &self,
        world_id: WorldId,
    ) -> Result<Vec<wt_observation::PaneObservationSnapshot>, String> {
        wt_observation::Gateway::pane_observations(self, world_id)
            .map_err(|error| error.to_string())
    }

    fn activate_world(&self, world_id: WorldId) -> Result<(), String> {
        wt_observation::Gateway::activate_world(self, world_id).map_err(|error| error.to_string())
    }

    fn deactivate_world(&self, world_id: WorldId) -> Result<(), String> {
        wt_observation::Gateway::deactivate_world(self, world_id).map_err(|error| error.to_string())
    }
}
