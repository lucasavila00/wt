// @generated automatically by Diesel CLI.

diesel::table! {
    api_mutation_results (owner, request_id) {
        owner -> Text,
        request_id -> Text,
        request_hash -> Text,
        response_json -> Nullable<Text>,
        expires_at_unix_ms -> BigInt,
        preserve_on_restart -> Bool,
    }
}

diesel::table! {
    agent_tool_reports (id) {
        id -> Integer,
        world_id -> Text,
        kind -> Text,
        description -> Text,
    }
}

diesel::table! {
    server_metadata (singleton) {
        singleton -> Integer,
        server_id -> Text,
    }
}

diesel::table! {
    worlds (world_id) {
        world_id -> Text,
        vcpus -> BigInt,
        memory_mib -> BigInt,
        disk_gib -> BigInt,
        compute_reserved -> Bool,
        disk_reserved_gib -> BigInt,
        owner -> Text,
        name -> Text,
        status -> Text,
        guest_ip -> Nullable<Text>,
        last_error -> Nullable<Text>,
        setup_fingerprint -> Text,
        ssh_user -> Nullable<Text>,
        ssh_host -> Nullable<Text>,
        ssh_port -> Nullable<Integer>,
        ssh_host_keys -> Text,
        created_at_unix_ms -> BigInt,
    }
}

diesel::joinable!(agent_tool_reports -> worlds (world_id));

diesel::allow_tables_to_appear_in_same_query!(
    api_mutation_results,
    agent_tool_reports,
    server_metadata,
    worlds
);
