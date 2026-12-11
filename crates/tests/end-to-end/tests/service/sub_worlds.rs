use super::support::{create, service, Worker};
use wt_control_protocol::{Operation, Response, World, WorldId};
use wt_server::service::world_owner;

fn created(response: Response) -> World {
    let Response::World { world } = response else {
        panic!("expected a world, got {response:?}");
    };
    *world
}

fn names(response: Response) -> Vec<String> {
    let Response::Worlds { worlds, .. } = response else {
        panic!("expected worlds, got {response:?}");
    };
    worlds
        .into_iter()
        .map(|world| world.name.to_string())
        .collect()
}

#[test]
fn a_world_manages_only_the_worlds_it_created() {
    let temp = tempfile::tempdir().unwrap();
    let keys = temp.path().join("world-keys");
    std::fs::create_dir(&keys).unwrap();
    let worker = Worker::default();
    let service = service(&temp, worker.clone()).with_world_keys_dir(keys.clone());
    let host = wt_server::SERVER_USER;

    let parent = created(
        service
            .execute(host, Operation::CreateWorld(create("parent")))
            .unwrap(),
    );
    let as_parent = world_owner(parent.world_id);
    let child = created(
        service
            .execute(&as_parent, Operation::CreateWorld(create("child")))
            .unwrap(),
    );
    let as_child = world_owner(child.world_id);
    let grandchild = created(
        service
            .execute(&as_child, Operation::CreateWorld(create("grandchild")))
            .unwrap(),
    );
    service
        .execute(host, Operation::CreateWorld(create("sibling")))
        .unwrap();

    // Each world authorizes the key of the world that created it.
    let provisioned = worker.provisioned_keys.lock().unwrap().clone();
    let stored_key = |world: WorldId| {
        std::fs::read_to_string(keys.join(format!("{world}.pub")))
            .unwrap()
            .trim()
            .to_owned()
    };
    assert_eq!(provisioned[0], (stored_key(parent.world_id), None));
    assert_eq!(
        provisioned[1],
        (
            stored_key(child.world_id),
            Some(stored_key(parent.world_id))
        )
    );
    assert_eq!(
        provisioned[2].1.as_deref(),
        Some(stored_key(child.world_id).as_str())
    );
    assert_eq!(child.owner, as_parent);

    assert_eq!(
        names(service.execute(host, Operation::ListWorlds).unwrap()),
        ["parent", "child", "grandchild", "sibling"]
    );
    assert_eq!(
        names(service.execute(&as_parent, Operation::ListWorlds).unwrap()),
        ["child"]
    );
    let hidden = service
        .execute(
            &as_parent,
            Operation::DeleteWorld {
                world_id: grandchild.world_id,
            },
        )
        .unwrap_err();
    assert_eq!(hidden.code, wt_control_protocol::ErrorCode::NotFound);

    // Deleting a world deletes the worlds it created first.
    service
        .execute(
            host,
            Operation::DeleteWorld {
                world_id: parent.world_id,
            },
        )
        .unwrap();
    assert_eq!(
        *worker.destroyed_disks.lock().unwrap(),
        [grandchild.world_id, child.world_id, parent.world_id]
    );
    assert_eq!(
        names(service.execute(host, Operation::ListWorlds).unwrap()),
        ["sibling"]
    );
    for world in [parent.world_id, child.world_id, grandchild.world_id] {
        assert!(!keys.join(format!("{world}.pub")).exists());
    }
}
