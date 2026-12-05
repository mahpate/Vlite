#Requires -Version 5.1
<#
DD-009 S8 acceptor policy, vlite.s8-acceptor-policy/1: decision 41's W1b, D9's acceptor policy (dd009-d9-v1.md,
section 2). The CI child drafts its content (decision 41 ruling 4); the owners name the required cases: S7a (S7),
S2 (s2-c), S3 (s3-b2) and S5 (cr-s4-1). dd009-s8-acceptor-policy.md describes it.

vlite-server compiles the file in (include_bytes!) and parses it (P1, d9_readers/policy.rs). D9 requires the
candidate's retained acceptor_policy to equal the compiled bytes exactly, and only an "approved" policy authorizes.
Approval means the coordinator lands "approved" bytes on HA, so D9 never approves its own producer.

The document is derived from the checkout wherever its facts live there, so it can't drift from what it describes:
- s7.required_cases (decision 41 section 1.7, S7a's list): the EXPECTED_TESTS registries of the two S7 targets, the
  #[test] functions of the bootstrap target, which has no registry, and ci.yml's HA_AZURITE_LIB_TESTS, each
  qualified by its cargo target (lib for the library's unit tests);
- s3-b2's required cases (S3): every #[test] function of the two test modules that backup_policy.rs mounts;
- cr-s4-1's (S5): S5's named list, each one checked against a #[test] function in source;
- s2-c's (S2): S2's named list, checked the same way; its gated lib cases pass only through its cfgs allowlist.
A capability whose owner has no list yet is 'pending': a draft carries the parser's placeholder case for it.
The approval inputs are not in the checkout: the run actor, of which only the object ID's SHA-256 is recorded
(decision 41, option (b)), and the approved capacity records' SHA-256s. A draft carries all-zero placeholders, and
an approved policy refuses them.
Its bytes are C(policy) in the restricted profile: printable ASCII, no BOM and no line ending, at most 64 KiB.
#>
# Loaded alone, this imports the harness and the C4 canonicalizer (s8-c4-evidence.ps1 loads the harness itself).
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }
if (-not (Test-Path Function:\ConvertTo-VLiteS8C4Canonical)) { . (Join-Path $PSScriptRoot 's8-c4-evidence.ps1') }

$script:VLiteS8AcceptorPolicySchema = 'vlite.s8-acceptor-policy/1'
$script:VLiteS8AcceptorPolicyPath = 'src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json'
$script:VLiteS8AcceptorPolicyMaxBytes = 65536
$script:VLiteS8AcceptorWorkflow = '.github/workflows/ci.yml'
$script:VLiteS8AcceptorS7Job = 'ha-azurite'
# P1's draft placeholders: an approved policy refuses each of them.
$script:VLiteS8AcceptorPlaceholderCase = 'synthetic_placeholder'
$script:VLiteS8AcceptorZeroGuid = '00000000-0000-0000-0000-000000000000'
$script:VLiteS8AcceptorZeroHash = '0' * 64
# S7's sources: the targets with an EXPECTED_TESTS registry, and the bootstrap target, whose #[test] functions are its
# whole list. S7a: 97 + 15 + 2, plus ci.yml's named lib tests.
$script:VLiteS8AcceptorS7Registries = @(
    @('ha_disposable_writer_azurite', 'tests/ha_disposable_writer_azurite.rs'),
    @('ha_disposable_writer_admission', 'tests/ha_disposable_writer_admission.rs'))
$script:VLiteS8AcceptorS7Functions = @(,@('authority_bootstrap_azurite', 'tests/authority_bootstrap_azurite.rs'))
# The capabilities, in decision 41's order. A case list comes from source ('modules') or from the owner ('named').
$script:VLiteS8AcceptorCapabilities = @(
    [ordered]@{ kind = 's2-c'; protocol = 'vlite.s2-c/1'; job_name = 'ha-s2-c'; source = 'named'
        # S2's list (dd009-s2-d9-readers.md, appendix): slice C's capacity, probe, journal and history tests, the W4 capacity-record
        # tests, the named start tests and the CLI's capacity-file precheck; the Azurite boundary case is S7's.
        # 13 lib cases are gated; each gate holds on ha-s2-c's runner (ubuntu-24.04, --features server,ha-fault-barriers).
        cfgs = @('#[cfg(unix)]', '#[cfg(target_os = "linux")]', '#[cfg(any(unix, windows))]', '#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]')
        cases = @(
            @('lib', 'server::writer_authority::disposable::tests::a_reservation_resamples_only_a_moved_ledger_and_at_most_four_times'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_capacity_record_that_cannot_be_published_sends_no_claim'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_claim_request_that_cannot_be_published_sends_no_claim'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_claimed_attempt_accounts_its_work_on_its_volume_and_journal'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_failed_allocations_release_is_never_retried'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_failed_release_quarantines_the_restored_attempt'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_planted_work_directory_quarantines_the_restored_attempt'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_release_whose_answer_is_lost_is_never_retried'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_restored_attempt_releases_its_charge_and_a_failed_one_keeps_it'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_root_with_entries_but_no_ledger_is_refused_before_the_authority_read'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_short_volume_at_the_download_quarantines_the_attempt_before_any_payload'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_start_publishes_its_capacity_record_before_its_claim_request'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_start_registers_its_history_after_its_reservation_and_before_its_intent'),
            @('lib', 'server::writer_authority::disposable::tests::flow::a_volume_that_cannot_be_sampled_before_the_claim_sends_no_claim'),
            @('lib', 'server::writer_authority::disposable::tests::flow::capacity_platform_drift_refuses_before_the_ledger_and_the_authority_read'),
            @('lib', 'server::writer_authority::disposable::tests::flow::gate::a_volume_filled_at_the_continue_gate_refuses_the_reservation'),
            @('lib', 'server::writer_authority::disposable::tests::flow::review_allocation_failure_does_not_leak_unused_restore_reservations'),
            @('lib', 'server::writer_authority::disposable::tests::flow::the_claim_request_is_published_before_the_one_claim_cas'),
            @('lib', 'server::writer_authority::disposable::tests::flow::the_restore_envelope_bounds_the_plan_before_any_reservation'),
            @('lib', 'server::writer_authority::disposable::tests::flow::the_restore_reservation_precedes_the_attempt_and_admits_equality'),
            @('lib', 'server::writer_authority::disposable::tests::the_capacity_file_is_required_and_loaded_at_the_precheck'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::adding_the_margin_overflows'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::an_envelope_term_at_u64_max_overflows_a_checked_addition'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::case_aliases_and_loose_json_refuse_both_inputs'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::doubling_overflows_before_the_margin'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::each_record_bound_refuses_with_its_rule'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::every_number_refuses_each_lexeme_that_is_not_an_exact_u64'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::exact_large_u64_values_are_admitted'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::filesystem_spellings'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::invalid_utf8_refuses_either_input'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::legitimate_profiles_are_admitted_and_carried'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::malformed_record_json_refuses'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::measured_directory_is_root_or_parent'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::measurement_fields_missing_null_or_repeated_refuse'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::measurement_malformed_or_not_one_line_refuses'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::measurement_nonstring_or_nonobject_values_refuse'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::measurement_schema_platform_and_binary_syntax_refuse'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::measurement_unknown_keys_refuse'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::output_at_the_size_limit_is_admitted_and_one_byte_more_refuses'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::profile_grammar_and_fixture_prefixes_refuse'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::record_bounds_admit_their_boundary_values'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::record_fields_missing_null_or_repeated_refuse'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::record_nonstring_or_nonobject_values_refuse'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::record_unknown_keys_refuse'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::record_whitespace_is_admitted'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::the_encoder_carries_the_measured_filesystem_and_binary'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::the_exact_overhead_and_peak_floors_are_admitted_as_a_product_capacity_file'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::the_golden_output_is_the_harness_bytes_and_production_refuses_its_profile'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::the_measurement_hash_covers_exactly_the_line'),
            @('lib', 'server::writer_authority::image::capacity::generator::tests::volume_counts_refuse_zero_totals_and_availability_above_totals'),
            @('lib', 'server::writer_authority::image::capacity::tests::a_new_volume_at_the_same_path_has_a_new_random_id'),
            @('lib', 'server::writer_authority::image::capacity::tests::a_root_replaced_while_a_reserve_waits_for_the_lock_is_refused_after_locking'),
            @('lib', 'server::writer_authority::image::capacity::tests::capacity_directory_with_public_permissions_refuses_without_writing'),
            @('lib', 'server::writer_authority::image::capacity::tests::capacity_file_binding_refuses_live_charges_and_rebinds_only_when_drained'),
            @('lib', 'server::writer_authority::image::capacity::tests::capacity_process_worker'),
            @('lib', 'server::writer_authority::image::capacity::tests::corrupted_ledger_and_replaced_volume_identity_fail_closed'),
            @('lib', 'server::writer_authority::image::capacity::tests::drained_ledger_rebind_invalidates_an_older_sample'),
            @('lib', 'server::writer_authority::image::capacity::tests::each_capacity_inequality_allows_equality_and_refuses_one_over'),
            @('lib', 'server::writer_authority::image::capacity::tests::empty_release_changes_nothing'),
            @('lib', 'server::writer_authority::image::capacity::tests::fresh_volume_is_durable_and_incomplete_or_nonempty_roots_refuse'),
            @('lib', 'server::writer_authority::image::capacity::tests::full_release_compacts_but_partial_release_keeps_the_charge'),
            @('lib', 'server::writer_authority::image::capacity::tests::injected_filesystem_drift_refuses_platform'),
            @('lib', 'server::writer_authority::image::capacity::tests::injected_filesystem_matches_platform_and_latest_value_wins_per_root'),
            @('lib', 'server::writer_authority::image::capacity::tests::injected_unreadable_filesystem_refuses_platform'),
            @('lib', 'server::writer_authority::image::capacity::tests::injections_use_canonical_roots_and_latest_values'),
            @('lib', 'server::writer_authority::image::capacity::tests::ledger_and_volume_reads_are_bounded_at_the_exact_limit'),
            @('lib', 'server::writer_authority::image::capacity::tests::ledger_sum_overflow_is_invalid_not_capacity'),
            @('lib', 'server::writer_authority::image::capacity::tests::load_bounds_and_hashes_the_exact_regular_file'),
            @('lib', 'server::writer_authority::image::capacity::tests::native_walk_errors_are_never_counted_as_zero'),
            @('lib', 'server::writer_authority::image::capacity::tests::outstanding_bytes_and_inodes_participate_in_every_bound'),
            @('lib', 'server::writer_authority::image::capacity::tests::oversized_ledger_write_is_refused_before_any_file_is_written'),
            @('lib', 'server::writer_authority::image::capacity::tests::parser_accepts_exact_bytes'),
            @('lib', 'server::writer_authority::image::capacity::tests::parser_refuses_invalid_inputs_without_echoing_content'),
            @('lib', 'server::writer_authority::image::capacity::tests::parser_rejects_unknown_duplicate_and_oversized_documents'),
            @('lib', 'server::writer_authority::image::capacity::tests::parser_requires_all_fields_and_integer_numbers_at_every_level'),
            @('lib', 'server::writer_authority::image::capacity::tests::platform_checks_binary_filesystem_os_and_architecture'),
            @('lib', 'server::writer_authority::image::capacity::tests::reincarnated_root_and_copied_identity_refuse'),
            @('lib', 'server::writer_authority::image::capacity::tests::replaced_lock_file_refuses_after_locking'),
            @('lib', 'server::writer_authority::image::capacity::tests::reservations_cas_and_partial_release_preserve_charge'),
            @('lib', 'server::writer_authority::image::capacity::tests::restore_envelope_limits_and_checked_arithmetic'),
            @('lib', 'server::writer_authority::image::capacity::tests::sample_file_and_ledger_fields_are_bound'),
            @('lib', 'server::writer_authority::image::capacity::tests::the_fresh_binary_hash_reads_the_executable_on_every_call'),
            @('lib', 'server::writer_authority::image::capacity::tests::two_real_processes_cannot_oversubscribe_and_exit_stays_charged'),
            @('lib', 'server::writer_authority::image::capacity::tests::unknown_and_fresh_measurements_fail_without_writes'),
            @('lib', 'server::writer_authority::image::capacity::tests::walk_accounting_is_platform_neutral_and_fail_closed'),
            @('lib', 'server::writer_authority::image::capacity::tests::walk_cap_accepts_exactly_the_cap_including_root'),
            @('lib', 'server::writer_authority::image::capacity::tests::walk_includes_subtrees_temporary_files_and_deduplicates_hardlinks'),
            @('lib', 'server::writer_authority::image::capacity::tests::zero_peaks_invalid_owners_and_arithmetic_overflow_refuse'),
            @('lib', 'server::writer_authority::image::history::tests::a_linked_history_epoch_or_fingerprint_directory_is_never_read'),
            @('lib', 'server::writer_authority::image::history::tests::a_record_is_bounded_before_it_is_written'),
            @('lib', 'server::writer_authority::image::history::tests::a_record_is_never_replaced_or_reopened'),
            @('lib', 'server::writer_authority::image::history::tests::a_record_that_does_not_read_back_exactly_refuses'),
            @('lib', 'server::writer_authority::image::history::tests::a_registration_and_its_claim_request_are_published_whole_and_read_back'),
            @('lib', 'server::writer_authority::image::history::tests::a_registration_under_a_root_is_in_its_attempts_epoch'),
            @('lib', 'server::writer_authority::image::history::tests::a_replica_name_is_recorded_verbatim_or_as_null'),
            @('lib', 'server::writer_authority::image::history::tests::an_absent_or_unreadable_history_is_never_an_empty_roster'),
            @('lib', 'server::writer_authority::image::history::tests::every_field_of_a_record_is_checked'),
            @('lib', 'server::writer_authority::image::history::tests::the_history_is_owner_only'),
            @('lib', 'server::writer_authority::image::history::tests::the_process_identity_names_this_process_of_this_boot'),
            @('lib', 'server::writer_authority::image::history::tests::the_reader_is_closed'),
            @('lib', 'server::writer_authority::image::journal::tests::a_created_journal_reads_back_every_acknowledged_entry'),
            @('lib', 'server::writer_authority::image::journal::tests::a_failed_append_changes_nothing_and_the_next_append_rotates'),
            @('lib', 'server::writer_authority::image::journal::tests::a_line_is_read_up_to_its_byte_bound_and_refused_above_it'),
            @('lib', 'server::writer_authority::image::journal::tests::a_reclaimed_name_reclaims_again_only_after_its_re_registration'),
            @('lib', 'server::writer_authority::image::journal::tests::a_rotation_cut_after_its_summary_reads_as_that_summary'),
            @('lib', 'server::writer_authority::image::journal::tests::a_segment_is_read_up_to_its_byte_bound_and_refused_above_it'),
            @('lib', 'server::writer_authority::image::journal::tests::a_summary_is_read_up_to_its_byte_bound_and_refused_above_it'),
            @('lib', 'server::writer_authority::image::journal::tests::a_torn_final_line_is_not_written_and_anywhere_else_is_corrupt'),
            @('lib', 'server::writer_authority::image::journal::tests::a_torn_summary_is_ignored_and_a_segment_above_the_newest_summary_is_corrupt'),
            @('lib', 'server::writer_authority::image::journal::tests::create_refuses_an_existing_directory'),
            @('lib', 'server::writer_authority::image::journal::tests::entries_and_summaries_round_trip_strictly'),
            @('lib', 'server::writer_authority::image::journal::tests::nothing_is_replaced_renamed_or_deleted'),
            @('lib', 'server::writer_authority::image::journal::tests::persisted_strings_are_json_inert_printable_ascii'),
            @('lib', 'server::writer_authority::image::journal::tests::reclaim_cross_checks_name_path_materialized_state_and_bytes'),
            @('lib', 'server::writer_authority::image::journal::tests::rotation_happens_after_exactly_b_e_entries'),
            @('lib', 'server::writer_authority::image::journal::tests::rotation_happens_before_a_line_would_pass_the_segment_bytes'),
            @('lib', 'server::writer_authority::image::journal::tests::the_journal_is_owner_only'),
            @('lib', 'server::writer_authority::image::journal::tests::the_largest_open_state_fits_one_summary'),
            @('lib', 'server::writer_authority::image::journal::tests::the_open_state_admits_b_s_items_and_refuses_the_next_opening_entry'),
            @('lib', 'server::writer_authority::image::journal::tests::transitions_refuse_what_the_open_state_does_not_hold'),
            @('lib', 'server::writer_authority::image::journal::tests::upload_debt_survives_settlement_and_rotation'),
            @('lib', 'server::writer_authority::image::membership::tests::a_capacity_record_is_confirmed_by_its_readback'),
            @('lib', 'server::writer_authority::image::membership::tests::a_capacity_record_is_published_once_and_read_back_against_its_member'),
            @('lib', 'server::writer_authority::image::membership::tests::a_capacity_record_that_disagrees_with_its_member_is_refused'),
            @('lib', 'server::writer_authority::image::membership::tests::the_capacity_record_is_frozen_beside_its_claim_request'),
            @('lib', 'server::writer_authority::image::probe::tests::a_capacity_file_built_from_the_manifest_passes_check_platform'),
            @('lib', 'server::writer_authority::image::probe::tests::a_file_symlink_or_missing_parent_root_is_refused'),
            @('lib', 'server::writer_authority::image::probe::tests::an_absent_root_is_measured_through_its_parent_and_never_created'),
            @('lib', 'server::writer_authority::image::probe::tests::an_unmeasurable_value_is_refused_never_zero'),
            @('lib', 'server::writer_authority::image::probe::tests::the_manifest_has_exactly_the_schema_keys_and_types'),
            @('lib', 'server::writer_authority::image::probe::tests::the_platform_is_the_running_binary_os_architecture_and_filesystem'),
            @('lib', 'server::writer_authority::image::probe::tests::the_probe_writes_nothing'),
            @('lib', 'server::writer_authority::image::probe::tests::the_volume_is_statvfs_of_the_measured_directory'),
            @('server_writer_authority_cli', 'disposable_capacity_files_are_checked_before_the_authority_is_read'))
        residuals = @(
            'Fresh capacity (decision 41): the fresh sample is the successor''s claim-time sample, taken under its ledger lock just before its claim, plus C2''s re-sample and 507 on every reservation while serving; no headroom is proven at D9 time.',
            'Seed preflight (decision 41 mode (a)): capacity is attributed, not observed: the approved record, the measurement and the generator''s output, admitted on a fresh volume of the measured size (S2 agent decision 30).',
            'F11 (S2 agent decision 27): a crashed attempt''s outstanding charge and leftover ledger.json.*.tmp files stay charged; C2 reclaims none of them, and the operator replaces the volume (on ACA, a new replica).',
            'F3: the volume identity (st_dev, st_ino, f_fsid) is strict; after a remount that changes it, every capacity operation refuses "volume identity" until the operator replaces the volume.',
            'RS7-F01-partial: a restore download that fails with part of the base already on the volume is covered by no lib or S7 test (S2, after S8 is live).') }
    [ordered]@{ kind = 's3-b2'; protocol = 'vlite.s3-b2/1'; job_name = 'ha-s3-b2'; source = 'modules'
        parent = 'src/server/backup_policy.rs'; module = 'server::backup_policy'
        mounts = @(@('b2_tests', 'backup_policy_b2_tests.rs'), @('reclaim_tests', 'backup_policy_reclaim_tests.rs'))
        residuals = @(
            'RS7-B06-spool: the spool charge is proven in-process only, and the offline spool reader is deferred until after S8',
            'D6: the S6 portions of B04-B09 are not process-proven') }
    [ordered]@{ kind = 'cr-s4-1'; protocol = 'vlite.cr-s4-1/1'; job_name = 'ha-cr-s4-1'; source = 'named'
        cases = @(
            @('lib', 'server::reader_apply::closure::authority_tests::absent_closes_resolves_and_restarts_without_holds_or_k2b'),
            @('lib', 'server::reader_apply::closure::authority_tests::absent_rejects_current_and_replacement_even_when_authorizer_accepts'),
            @('lib', 'server::reader_apply::closure::production::tests::absent_inputs_fail_closed_without_startup_and_pass_each_error_through'),
            @('lib', 'server::reader_apply::closure::production::tests::absent_plan_is_byte_stable_across_successor_appends_finish_resume_and_supersede'),
            @('lib', 'server::reader_apply::closure::production::tests::absent_plan_uses_checkpoint_a_and_fresh_roster_target_and_live_route'),
            @('lib', 'server::reader_apply::closure::production::tests::absent_refuses_holds_and_ambiguous_checkpoint_settles_without_them'),
            @('lib', 'server::reader_apply::closure::production::tests::no_readers_seam_rechecks_name_sha256_and_etag_on_every_proof'),
            @('lib', 'server::reader_apply::closure::production::tests::reader_enrollment_never_uses_absent_inputs_closures_or_ledger_holds'),
            @('lib', 'server::reader_apply::enrollment::tests::enrollment_verify_refuses_forged_replayed_stale_or_missing_linkage'),
            @('lib', 'server::reader_apply::tests::strict_enroll_authenticates_both_objects_before_pins_or_slots'),
            @('lib', 'server::reader_apply::tests::strict_marked_authority_refuses_a_legacy_config_before_listing_pins_or_slots'),
            @('lib', 'server::reader_apply::tests::strict_reader_binding_generation_must_match_its_service'),
            @('lib', 'server::reader_apply::tests::strict_reenrollment_accepts_only_a_later_baseline_of_the_same_claim'),
            @('lib', 'server::tenant_provisioning::seed::no_readers_authorization::tests::k4_composition::k4_real_wp_b1_accepts_production_begin_finish_and_rejects_k3_inventory'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_authority_moving_before_the_claim_is_stale_and_claims_nothing'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_enrollment_binding_is_recorded_fence_held_after_the_claim'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_evidence_binding_dispatches_like_the_worker'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_managed_change_never_reaches_ordinary_resolve_the_adapter_or_a_claim'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_profile_disagreement_or_bad_authority_refuses_without_fallback'),
            @('server_reader_apply_cli', 'legacy_reader_with_memory_bindings_is_unchanged'),
            @('server_reader_apply_cli', 'strict_reader_refuses_memory_bindings_before_any_effect'))
        residuals = @(
            'ReaderEnrollment is Unavailable in production: S8 v1''s tenant has no readers (approved-empty ABSENT, decision 40a); the strict-reader path is evidenced by these tests only.',
            'K3''s production adapters (port/journal adapter, durable resume driver, parent lifecycle composition, serving/route readback adapter, cross-process closed-work registry, handle-relative slot/root resolver) are not installed; live S7/process qualification of them is outstanding.',
            'K4/K5/K6 hold and release mutants survive under approved-empty ABSENT as dormant Handoff-path faults; with K3-F2, K3-F3 and RK1 they are deferred to the Handoff (K5) round.',
            'K2-M9 (enrollment accepting an unmarked authority) was not executed.',
            'Production reader evidence is Evidence::none(); a production provider must independently authenticate and open read-capable Sets.') }
)

function Read-VLiteS8AcceptorSource([string]$Root, [string]$Path) {
    # Strict UTF-8 with LF lines: a CRLF checkout of an LF file reads the same.
    $full = Join-Path $Root $Path.Replace('/', [IO.Path]::DirectorySeparatorChar)
    if (-not [IO.File]::Exists($full)) { throw "s8_acceptor_policy_refused: source: $Path is missing" }
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString([IO.File]::ReadAllBytes($full)) } catch { throw "s8_acceptor_policy_refused: source: $Path is not UTF-8" }
    if ($text.Length -gt 0 -and [string]::Equals($text[0], [char]0xfeff, [StringComparison]::Ordinal)) { $text = $text.Substring(1) }
    return $text.Replace("`r`n", "`n")
}

function Get-VLiteS8AcceptorRegistry([string]$Root, [string]$Path) {
    # const EXPECTED_TESTS: [&str; N] = [ one "name", per line ]; declared once, with N its exact entry count.
    $refusal = "s8_acceptor_policy_refused: s7: $Path has no single exact EXPECTED_TESTS registry"
    $text = Read-VLiteS8AcceptorSource $Root $Path
    $found = [regex]::Matches($text, '(?m)^const EXPECTED_TESTS: \[&str; ([0-9]+)\] = \[\n((?:    "[a-z0-9_]+",\n)*)\];$')
    if ($found.Count -ne 1 -or [regex]::Matches($text, '(?m)^\s*(?:pub(?:\([^)]*\))? )?(?:const|static) EXPECTED_TESTS\b').Count -ne 1) { throw $refusal }
    $names = @(foreach ($entry in [regex]::Matches($found[0].Groups[2].Value, '"([a-z0-9_]+)"')) { $entry.Groups[1].Value })
    if ($names.Count -eq 0 -or $names.Count -ne [int]$found[0].Groups[1].Value) { throw $refusal }
    return ,([string[]]$names)
}

function Get-VLiteS8AcceptorTestFunctions([string]$Root, [string]$Path, [switch]$Nested, [string[]]$Cfgs = @()) {
    # Strict (a target's file or a mounted test module): every #[test] opens the attribute stack of a top-level plain
    # fn without cfg, or it refuses, because such a case would be missed or would not run everywhere. -Nested (a
    # module tree searched for named cases): the plain #[test] functions at any depth, ungated or gated only by
    # attribute lines that -Cfgs lists exactly; others are skipped.
    $text = Read-VLiteS8AcceptorSource $Root $Path
    $indent = if ($Nested) { '[ \t]*' } else { '' }
    $names = [Collections.Generic.List[string]]::new()
    foreach ($function in [regex]::Matches($text, "(?m)^(?<attrs>(?:$indent#\[[^\n]*\]\n)*)$indent(?:pub(?:\([^)]*\))? )?fn (?<name>[a-z0-9_]+)\(\)")) {
        $attributes = $function.Groups['attrs'].Value
        if (-not [regex]::IsMatch($attributes, "(?m)^$indent#\[test\]$")) { continue }
        if ([regex]::IsMatch($attributes, '#\[cfg')) {
            if (-not $Nested) { throw "s8_acceptor_policy_refused: source: $Path gates the test $($function.Groups['name'].Value) with cfg" }
            $gates = @(foreach ($line in $attributes.Split("`n")) { if ($line.Contains('#[cfg')) { $line.Trim() } })
            if (@($gates | Where-Object { ([Array]::IndexOf([string[]]@($Cfgs), [string]$_) -lt 0) }).Count -gt 0) { continue }
        }
        $names.Add($function.Groups['name'].Value)
    }
    if (-not $Nested -and [regex]::Matches($text, '(?m)^[ \t]*#\[test\]').Count -ne $names.Count) {
        throw "s8_acceptor_policy_refused: source: $Path has a #[test] that is not a top-level plain function's"
    }
    return ,([string[]]$names.ToArray())
}

function Get-VLiteS8AcceptorWorkflow([string]$Root) {
    # ci.yml's HA Azurite targets and named lib tests, and its job names.
    $text = Read-VLiteS8AcceptorSource $Root $script:VLiteS8AcceptorWorkflow
    $refusal = "s8_acceptor_policy_refused: s7: $script:VLiteS8AcceptorWorkflow"
    $targets = [regex]::Matches($text, '(?m)^      HA_AZURITE_TARGETS: ([a-z0-9_ ]+)$')
    $lib = [regex]::Matches($text, '(?m)^      HA_AZURITE_LIB_TESTS: >-\n((?:        [^\n]+\n)+)')
    if ($targets.Count -ne 1 -or $lib.Count -ne 1) { throw "$refusal has no single HA_AZURITE_TARGETS and HA_AZURITE_LIB_TESTS" }
    $libTests = @($lib[0].Groups[1].Value.Split("`n") | Where-Object { $_.Length -gt 0 } | ForEach-Object { $_.Substring(8) })
    foreach ($case in $libTests) {
        if ($case -cnotmatch '\A[a-z0-9_]+(?:::[a-z0-9_]+)+\z') { throw "$refusal names a lib test outside the path grammar" }
    }
    $jobsAt = [regex]::Matches($text, '(?m)^jobs:\n')
    if ($jobsAt.Count -ne 1) { throw "$refusal has no single jobs section" }
    $jobs = @(foreach ($job in [regex]::Matches($text.Substring($jobsAt[0].Index + $jobsAt[0].Length), '(?m)^  ([a-z0-9][a-z0-9_-]*):$')) { $job.Groups[1].Value })
    return @{ targets = [string[]]@($targets[0].Groups[1].Value.Split(' ', [StringSplitOptions]::RemoveEmptyEntries)); lib = [string[]]$libTests; jobs = [string[]]$jobs }
}

function ConvertTo-VLiteS8AcceptorCases([object[]]$Pairs, [string]$Label) {
    # [{case, target}] sorted ordinally by target, then case, as P1's parser requires; a duplicate refuses.
    $keys = [string[]]@(foreach ($pair in $Pairs) {
        if ($pair[0] -cnotmatch '\A[a-z0-9_]+\z' -or $pair[1] -cnotmatch '\A[a-z0-9_]+(?:::[a-z0-9_]+)*\z') { throw "s8_acceptor_policy_refused: $Label case grammar" }
        "$($pair[0])`n$($pair[1])"
    })
    [Array]::Sort($keys, [StringComparer]::Ordinal)
    for ($index = 1; $index -lt $keys.Count; $index++) {
        if ([string]::Equals($keys[$index - 1], $keys[$index], [StringComparison]::Ordinal)) { throw "s8_acceptor_policy_refused: $Label has a duplicate case" }
    }
    return ,([object[]]@(foreach ($key in $keys) { $parts = $key.Split("`n"); [ordered]@{ case = $parts[1]; target = $parts[0] } }))
}

function Get-VLiteS8AcceptorS7Cases([string]$Root) {
    $workflow = Get-VLiteS8AcceptorWorkflow $Root
    $pairs = [Collections.Generic.List[object]]::new()
    foreach ($source in @($script:VLiteS8AcceptorS7Registries) + @($script:VLiteS8AcceptorS7Functions)) {
        if (([Array]::IndexOf([string[]]$workflow.targets, [string]$source[0]) -lt 0)) { throw "s8_acceptor_policy_refused: s7: $($source[0]) is not an HA_AZURITE_TARGETS target" }
    }
    foreach ($source in $script:VLiteS8AcceptorS7Registries) { foreach ($name in (Get-VLiteS8AcceptorRegistry $Root $source[1])) { $pairs.Add(@($source[0], $name)) } }
    foreach ($source in $script:VLiteS8AcceptorS7Functions) { foreach ($name in (Get-VLiteS8AcceptorTestFunctions $Root $source[1])) { $pairs.Add(@($source[0], $name)) } }
    foreach ($case in $workflow.lib) { $pairs.Add(@('lib', $case)) }
    return ,(ConvertTo-VLiteS8AcceptorCases $pairs.ToArray() 's7')
}

function Get-VLiteS8AcceptorModuleCases([string]$Root, $Capability) {
    # Every #[test] function of each test module the parent mounts as #[cfg(test)] #[path = "<file>"] mod <name>;.
    $parent = Read-VLiteS8AcceptorSource $Root $Capability.parent
    $directory = $Capability.parent.Substring(0, $Capability.parent.LastIndexOf('/', [StringComparison]::Ordinal))
    $pairs = [Collections.Generic.List[object]]::new()
    foreach ($mount in $Capability.mounts) {
        $declaration = "#[cfg(test)]`n#[path = `"$($mount[1])`"]`nmod $($mount[0]);`n"
        if ($parent.Split([string[]]@($declaration), [StringSplitOptions]::None).Count -ne 2) {
            throw "s8_acceptor_policy_refused: $($Capability.kind): $($Capability.parent) does not mount $($mount[1]) once as $($mount[0])"
        }
        $names = Get-VLiteS8AcceptorTestFunctions $Root "$directory/$($mount[1])"
        if ($names.Count -eq 0) { throw "s8_acceptor_policy_refused: $($Capability.kind): $($mount[1]) has no test" }
        foreach ($name in $names) { $pairs.Add(@('lib', "$($Capability.module)::$($mount[0])::$name")) }
    }
    return ,(ConvertTo-VLiteS8AcceptorCases $pairs.ToArray() $Capability.kind)
}

function Assert-VLiteS8AcceptorNamedCases([string]$Root, $Capability) {
    # Each named case is a #[test] function in source: a lib case in its top-level module's files, any other target's
    # at the top level of tests/<target>.rs. The CI job's exact count proves the full paths. A lib case may sit behind
    # a cfg line that the capability's allowlist names exactly, because it holds on that job's runner; a target's file
    # is scanned strictly.
    $cfgs = [string[]]@(if ($Capability.Contains('cfgs')) { $Capability.cfgs })
    foreach ($cfg in $cfgs) {
        if ($cfg -cnotmatch '\A#\[cfg\([a-z0-9_ ="(),-]+\)\]\z') { throw "s8_acceptor_policy_refused: $($Capability.kind): cfg grammar: $cfg" }
    }
    $sources = @{}
    foreach ($case in $Capability.cases) {
        $leaf = $case[1].Substring($case[1].LastIndexOf(':', [StringComparison]::Ordinal) + 1)
        if ([string]::Equals($case[0], 'lib', [StringComparison]::Ordinal)) {
            $segments = $case[1].Split([string[]]@('::'), [StringSplitOptions]::None)
            if ($segments.Count -lt 3 -or -not [string]::Equals($segments[0], 'server', [StringComparison]::Ordinal)) {
                throw "s8_acceptor_policy_refused: $($Capability.kind): $($case[1]) is not a server module's test"
            }
            $scope = "src/server/$($segments[1])"
            if (-not $sources.ContainsKey($scope)) {
                $base = Join-Path $Root ($scope.Replace('/', [IO.Path]::DirectorySeparatorChar))
                $files = @(@(Get-Item -LiteralPath "$base.rs" -ErrorAction Ignore) + @(Get-ChildItem -LiteralPath (Split-Path $base) -Filter "$($segments[1])_*.rs" -File -ErrorAction Ignore) +
                    @(if ([IO.Directory]::Exists($base)) { Get-ChildItem -LiteralPath $base -Filter '*.rs' -File -Recurse }))
                $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
                foreach ($file in $files) {
                    $relative = $file.FullName.Substring($Root.TrimEnd('\', '/').Length + 1).Replace([IO.Path]::DirectorySeparatorChar, '/')
                    foreach ($name in (Get-VLiteS8AcceptorTestFunctions $Root $relative -Nested -Cfgs $cfgs)) { $null = $names.Add($name) }
                }
                $sources[$scope] = $names
            }
        } else {
            $scope = "tests/$($case[0]).rs"
            if (-not $sources.ContainsKey($scope)) {
                $sources[$scope] = [Collections.Generic.HashSet[string]]::new([string[]](Get-VLiteS8AcceptorTestFunctions $Root $scope), [StringComparer]::Ordinal)
            }
        }
        if (-not $sources[$scope].Contains($leaf)) { throw "s8_acceptor_policy_refused: $($Capability.kind): no #[test] fn $leaf in $scope" }
    }
}

function Get-VLiteS8AcceptorCapabilities([string]$Root) {
    return ,([object[]]@(foreach ($capability in $script:VLiteS8AcceptorCapabilities) {
        if ($capability.Contains('cfgs') -and -not [string]::Equals($capability.source, 'named', [StringComparison]::Ordinal)) {
            throw "s8_acceptor_policy_refused: $($capability.kind): cfgs are for named cases only"
        }
        if ([string]::Equals($capability.source, 'modules', [StringComparison]::Ordinal)) {
            $cases = Get-VLiteS8AcceptorModuleCases $Root $capability
        } elseif ([string]::Equals($capability.source, 'named', [StringComparison]::Ordinal)) {
            Assert-VLiteS8AcceptorNamedCases $Root $capability
            $cases = ConvertTo-VLiteS8AcceptorCases $capability.cases $capability.kind
        } else {
            $cases = ConvertTo-VLiteS8AcceptorCases @(,@('lib', $script:VLiteS8AcceptorPlaceholderCase)) $capability.kind
        }
        [ordered]@{ job_name = $capability.job_name; kind = $capability.kind; protocol = $capability.protocol
            required_cases = $cases; residuals = [string[]]@($capability.residuals) }
    }))
}

function ConvertTo-VLiteS8AcceptorRunActor([string]$DirectoryId, [string]$ObjectId) {
    # Decision 41 option (b): the object ID's SHA-256 only, over the lowercase GUID's ASCII, never the ID itself.
    $guid = '\A[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\z'
    if ($DirectoryId -cnotmatch $guid -or $ObjectId -cnotmatch $guid) { throw 's8_acceptor_policy_refused: run_actor: a directory or object ID is not a GUID' }
    return [ordered]@{ directory_id = $DirectoryId.ToLowerInvariant()
        object_id_sha256 = (Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes($ObjectId.ToLowerInvariant()))) }
}

function Get-VLiteS8AcceptorResourceGroupId {
    # P1's form: /subscriptions/<lowercase GUID>/resourcegroups/<lowercase name>.
    return "/subscriptions/$($script:VLiteS8Subscription.ToLowerInvariant())/resourcegroups/$($script:VLiteS8Group.ToLowerInvariant())"
}

function New-VLiteS8AcceptorPolicy {
    # A draft carries P1's placeholders unless given approval inputs; an approved policy requires real ones.
    param([string]$Root = $script:VLiteS8Repo, [string]$Status = 'draft', $RunActor = $null, [string[]]$CapacityRecords = @())
    if (([Array]::IndexOf([string[]]@('draft', 'approved'), [string]$Status) -lt 0)) { throw 's8_acceptor_policy_refused: status' }
    if ($null -eq $RunActor) { $RunActor = [ordered]@{ directory_id = $script:VLiteS8AcceptorZeroGuid; object_id_sha256 = $script:VLiteS8AcceptorZeroHash } }
    if ($CapacityRecords.Count -eq 0) { $CapacityRecords = @($script:VLiteS8AcceptorZeroHash) }
    $records = [string[]]@($CapacityRecords)
    [Array]::Sort($records, [StringComparer]::Ordinal)
    $policy = [ordered]@{
        acceptor = [ordered]@{ authentication_kind = 'entra-managed-identity'; verb = 'tenant-deployment d9-accept'; workload = 'drv' }
        capabilities = Get-VLiteS8AcceptorCapabilities $Root
        capacity = [ordered]@{ approved_records = $records }
        controls = [ordered]@{ campaign_ended = 'control/v1/campaign-ended.json'; revoked_prefix = 'control/v1/revoked/' }
        domain = 's8-campaign'
        locators = [ordered]@{ image_receipt = 'receipts/v1/image.json'; request_prefix = 'requests/v1/' }
        repository = 'mahpate/Vlite'
        resource_group_id = Get-VLiteS8AcceptorResourceGroupId
        run_actor = [ordered]@{ directory_id = [string]$RunActor.directory_id; object_id_sha256 = [string]$RunActor.object_id_sha256 }
        s7 = [ordered]@{ job_name = $script:VLiteS8AcceptorS7Job; required_cases = Get-VLiteS8AcceptorS7Cases $Root; workflow_path = $script:VLiteS8AcceptorWorkflow }
        schema = $script:VLiteS8AcceptorPolicySchema
        status = $Status
    }
    Assert-VLiteS8AcceptorPolicy $policy $Root
    return $policy
}

function Assert-VLiteS8AcceptorPolicy($Policy, [string]$Root = $script:VLiteS8Repo) {
    # P1's parser rules, so a generated policy always parses, and approval's: no placeholder, every job in ci.yml.
    $refusal = 's8_acceptor_policy_refused'
    if ($Policy.run_actor.directory_id -cnotmatch '\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z' -or
        $Policy.run_actor.object_id_sha256 -cnotmatch '\A[0-9a-f]{64}\z') { throw "${refusal}: run_actor" }
    $records = [string[]]@($Policy.capacity.approved_records)
    if ($records.Count -eq 0) { throw "${refusal}: capacity" }
    for ($index = 0; $index -lt $records.Count; $index++) {
        if ($records[$index] -cnotmatch '\A[0-9a-f]{64}\z' -or ($index -gt 0 -and [string]::CompareOrdinal($records[$index - 1], $records[$index]) -ge 0)) { throw "${refusal}: capacity" }
    }
    $lists = @(,@('s7', $Policy.s7.job_name, $Policy.s7.required_cases)) + @(foreach ($capability in $Policy.capabilities) { ,@($capability.kind, $capability.job_name, $capability.required_cases) })
    if (@($Policy.capabilities).Count -ne 3 -or (-not [string]::Equals((@($Policy.capabilities | ForEach-Object { $_.kind }) -join ','), 's2-c,s3-b2,cr-s4-1', [StringComparison]::Ordinal))) { throw "${refusal}: capabilities" }
    foreach ($list in $lists) {
        $cases = @($list[2])
        if ([string]::IsNullOrEmpty($list[1]) -or $cases.Count -eq 0) { throw "${refusal}: $($list[0]) needs a job and cases" }
        for ($index = 1; $index -lt $cases.Count; $index++) {
            $order = [string]::CompareOrdinal($cases[$index - 1].target, $cases[$index].target)
            if ($order -eq 0) { $order = [string]::CompareOrdinal($cases[$index - 1].case, $cases[$index].case) }
            if ($order -ge 0) { throw "${refusal}: $($list[0]) cases are not strictly ascending" }
        }
    }
    foreach ($capability in $Policy.capabilities) {
        if (@($capability.residuals | Where-Object { [string]::IsNullOrEmpty($_) }).Count -gt 0) { throw "${refusal}: $($capability.kind) residual" }
    }
    if ([string]::Equals($Policy.status, 'approved', [StringComparison]::Ordinal)) {
        if ([string]::Equals($Policy.run_actor.directory_id, $script:VLiteS8AcceptorZeroGuid, [StringComparison]::Ordinal) -or
            [string]::Equals($Policy.run_actor.object_id_sha256, $script:VLiteS8AcceptorZeroHash, [StringComparison]::Ordinal) -or
            [string]::Equals($Policy.run_actor.object_id_sha256, (Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes($script:VLiteS8AcceptorZeroGuid))), [StringComparison]::Ordinal)) {
            throw "${refusal}: approval: the run actor is a placeholder"
        }
        if (([Array]::IndexOf([string[]]$records, [string]$script:VLiteS8AcceptorZeroHash) -ge 0)) { throw "${refusal}: approval: a capacity record is a placeholder" }
        foreach ($list in $lists) {
            if (@($list[2] | Where-Object { [string]::Equals($_.case, $script:VLiteS8AcceptorPlaceholderCase, [StringComparison]::Ordinal) }).Count -gt 0) {
                throw "${refusal}: approval: $($list[0]) still has the placeholder case"
            }
        }
        $jobs = (Get-VLiteS8AcceptorWorkflow $Root).jobs
        foreach ($list in $lists) { if (([Array]::IndexOf([string[]]$jobs, [string]$list[1]) -lt 0)) { throw "${refusal}: approval: $($list[0])'s job $($list[1]) is not in $script:VLiteS8AcceptorWorkflow" } }
    }
}

function Get-VLiteS8AcceptorPolicyBytes {
    param([string]$Root = $script:VLiteS8Repo, [string]$Status = 'draft', $RunActor = $null, [string[]]$CapacityRecords = @())
    # C(policy) in the C4 restricted profile, which refuses anything but printable ASCII, so there is no line ending.
    $bytes = [Text.Encoding]::ASCII.GetBytes((ConvertTo-VLiteS8C4Canonical (New-VLiteS8AcceptorPolicy -Root $Root -Status $Status -RunActor $RunActor -CapacityRecords $CapacityRecords)))
    if ($bytes.Length -gt $script:VLiteS8AcceptorPolicyMaxBytes) { throw "s8_acceptor_policy_refused: the policy exceeds $script:VLiteS8AcceptorPolicyMaxBytes bytes" }
    return ,$bytes
}

function Assert-VLiteS8AcceptorPolicyFile([byte[]]$Committed, [string]$Root = $script:VLiteS8Repo) {
    # The committed bytes must be exactly what this checkout derives, with the committed file's own status and
    # approval inputs, so every derived section is held to the checkout.
    $refusal = 's8_acceptor_policy_refused: the committed policy is not C(policy) for this checkout'
    try {
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Committed)
        $document = ConvertFrom-VLiteS8Json $text
    } catch { throw $refusal }
    if ($document -isnot [Collections.IDictionary] -or $document.run_actor -isnot [Collections.IDictionary] -or $document.capacity -isnot [Collections.IDictionary]) { throw $refusal }
    $expected = Get-VLiteS8AcceptorPolicyBytes -Root $Root -Status ([string]$document.status) -RunActor $document.run_actor -CapacityRecords ([string[]]@($document.capacity.approved_records))
    if (-not [string]::Equals([Convert]::ToBase64String($expected), [Convert]::ToBase64String($Committed), [StringComparison]::Ordinal)) { throw $refusal }
}

function Get-VLiteS8AcceptorPolicyRewrite([byte[]]$Committed, [string]$Root = $script:VLiteS8Repo) {
    # -WritePolicy's bytes: every derived section from this checkout, with the committed file's own status and approval
    # inputs, read as Assert-VLiteS8AcceptorPolicyFile reads them. A regeneration never turns the approved policy back
    # into a draft (approval is the coordinator landing approved bytes on HA); with no committed file it is the draft.
    if ($null -eq $Committed) { $bytes = Get-VLiteS8AcceptorPolicyBytes -Root $Root; return ,$bytes }
    $refusal = 's8_acceptor_policy_refused: the committed policy is unreadable; restore it from git before regenerating'
    try {
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Committed)
        $policy = ConvertFrom-VLiteS8Json $text
    } catch { throw $refusal }
    if ($policy -isnot [Collections.IDictionary] -or $policy.run_actor -isnot [Collections.IDictionary] -or $policy.capacity -isnot [Collections.IDictionary]) { throw $refusal }
    $bytes = Get-VLiteS8AcceptorPolicyBytes -Root $Root -Status ([string]$policy.status) -RunActor $policy.run_actor -CapacityRecords ([string[]]@($policy.capacity.approved_records))
    return ,$bytes
}
