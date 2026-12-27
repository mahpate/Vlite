"""Check bundled OpenAPI references and route parameter declarations."""
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
METHODS = {"get", "put", "post", "delete", "options", "head", "patch", "trace"}


def resolve(document, reference):
    if not reference.startswith("#/"):
        raise ValueError(f"external reference is not bundled: {reference}")
    value = document
    for token in reference[2:].split("/"):
        value = value[token.replace("~1", "/").replace("~0", "~")]
    return value


def validate(document):
    if document.get("openapi") != "3.1.0":
        raise ValueError("expected OpenAPI 3.1.0")

    def visit(value):
        if isinstance(value, dict):
            if "$ref" in value:
                resolve(document, value["$ref"])
            for item in value.values():
                visit(item)
        elif isinstance(value, list):
            for item in value:
                visit(item)

    visit(document)
    identifiers = set()
    for path, entry in document["paths"].items():
        if not path.startswith("/"):
            raise ValueError(f"invalid route: {path}")
        expected = set(re.findall(r"\{([^{}]+)\}", path))
        for method, operation in entry.items():
            if method not in METHODS:
                continue
            if not operation.get("responses"):
                raise ValueError(f"missing responses: {method} {path}")
            parameters = entry.get("parameters", []) + operation.get("parameters", [])
            declared = set()
            for parameter in parameters:
                if "$ref" in parameter:
                    parameter = resolve(document, parameter["$ref"])
                if parameter.get("in") == "path":
                    if parameter.get("required") is not True:
                        raise ValueError(f"optional path parameter: {method} {path}")
                    declared.add(parameter["name"])
            if declared != expected:
                raise ValueError(f"path parameters do not match: {method} {path}")
            identifier = operation.get("operationId")
            if identifier:
                if identifier in identifiers:
                    raise ValueError(f"duplicate operationId: {identifier}")
                identifiers.add(identifier)


class OpenApiTests(unittest.TestCase):
    def test_bundled_document(self):
        validate(json.loads((ROOT / "src" / "openapi.json").read_text(encoding="utf-8")))

    def test_rejects_missing_reference(self):
        with self.assertRaises(KeyError):
            validate({
                "openapi": "3.1.0", "paths": {},
                "value": {"$ref": "#/components/schemas/Missing"},
            })

    def test_feature_contract_surfaces(self):
        document = json.loads((ROOT / "src" / "openapi.json").read_text(encoding="utf-8"))
        request = document["components"]["schemas"]["SearchRequest"]
        self.assertEqual(set(request["properties"]["mode"]["enum"]), {
            "exact", "approximate", "approximate_ready", "auto", "hybrid",
        })
        legacy = document["paths"]["/v1/search"]["post"]["requestBody"]
        self.assertEqual(legacy["content"]["application/json"]["schema"],
                         {"$ref": "#/components/schemas/SearchRequest"})
        response = document["paths"]["/v1/capabilities"]["get"]["responses"]["200"]
        capabilities = response["content"]["application/json"]["schema"]
        self.assertIn("format_version", capabilities["required"])
        self.assertIn("scoped", capabilities["properties"]["role"]["enum"])
        metrics = document["paths"]["/metrics"]["get"]["responses"]["200"]["content"]
        self.assertIn("text/plain", metrics)

    def test_batch_routes_document_the_handler_answers(self):
        paths = json.loads((ROOT / "src" / "openapi.json").read_text(encoding="utf-8"))["paths"]
        legacy = paths["/v1/batches"]["post"]["responses"]
        named = paths["/v1/collections/{c}/batches"]["post"]["responses"]
        # One handler serves both routes: success is 204 No Content, never 200.
        for responses in (legacy, named):
            self.assertIn("204", responses)
            self.assertNotIn("200", responses)
            self.assertNotIn("content", responses["204"])
        # The named route answers what the legacy one does, plus a 403 (read_only
        # or forbidden_scope, from route authorization and the collection guard)
        # and the guard's 404 (collection_not_found). The legacy entry lists no
        # 403 although the shared handler refuses a read-only token there too.
        self.assertEqual(set(named), set(legacy) | {"403", "404"})
        for status, response in legacy.items():
            self.assertEqual(named[status], response, status)

    def test_rejects_missing_path_parameter(self):
        with self.assertRaises(ValueError):
            validate({
                "openapi": "3.1.0",
                "paths": {"/items/{id}": {"get": {"responses": {"200": {}}}}},
            })

    def test_tenant_deployment_routes_are_registered_with_their_contracts(self):
        document = json.loads((ROOT / "src" / "openapi.json").read_text(encoding="utf-8"))
        paths, schemas = document["paths"], document["components"]["schemas"]
        source = (ROOT / "src" / "server" / "tenant_provisioning.rs").read_text(encoding="utf-8")
        routes = re.search(r"fn routes\(\).*?\n}", source, re.S).group(0)
        served = set(re.findall(r'"(/v1/admin/tenant-deployment[^"]*)",?\s*(get|post)\(', routes))
        self.assertEqual(len(served), 12, served)
        # Every served route is documented, with no extra method.
        for path, method in served:
            self.assertTrue(path in paths, f"{path} is not in src/openapi.json")
            self.assertIn(method, paths[path], path)
            self.assertEqual(set(paths[path]) - {"parameters"}, {method}, path)
        submission = {"$ref": "#/components/schemas/TenantDeploymentSubmission"}
        action = {"$ref": "#/components/schemas/TenantDeploymentAction"}

        def body(path):
            return paths[path]["post"]["requestBody"]["content"]["application/json"]["schema"]

        submits = [path for path, method in served
                   if method == "post" and not path.endswith(("{action}", "/ready", "/reader-plan", "/approve-readers", "/seed-writer", "/deliver-writer-key"))]
        self.assertEqual(len(submits), 4)
        for path in submits:
            if path == "/v1/admin/tenant-deployments":
                self.assertEqual(body(path), {"oneOf": [
                    submission, {"$ref": "#/components/schemas/DedicatedTenantCreate"}]})
            else:
                self.assertEqual(body(path), submission, path)
            responses = paths[path]["post"]["responses"]
            self.assertTrue({"200", "202", "401", "403", "409", "422", "503"} <= set(responses),
                            path)
            for status in ("200", "202"):
                answer = responses[status]["content"]["application/json"]["schema"]
                self.assertEqual(answer, {"$ref": "#/components/schemas/TenantDeploymentAccepted"})
        create = paths["/v1/admin/tenant-deployments"]["post"]
        dedicated = schemas["DedicatedTenantCreate"]
        self.assertFalse(dedicated["additionalProperties"])
        self.assertEqual(set(dedicated["required"]), {"dedicated_profile", "name"})
        self.assertEqual(set(dedicated["properties"]), {"dedicated_profile", "name", "max_vectors"})
        caps = paths["/v1/capabilities"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
        self.assertIn("dedicated_aca_profiles", caps["properties"])
        self.assertIn("dedicated_aca", schemas["TenantDeploymentOperation"]["properties"])
        option, = create["parameters"]
        self.assertEqual((option["name"], option["in"], option["schema"]),
                         ("reader_trust", "query", {"type": "boolean", "default": False}))
        self.assertIn("reader_trust_unavailable", create["responses"]["409"]["description"])
        self.assertIn("archive_target_namespace_mismatch", create["responses"]["409"]["description"])
        self.assertIn("archive_target_conflict", create["responses"]["409"]["description"])
        self.assertIn("writer_storage_conflict", create["responses"]["409"]["description"])
        accepted = schemas["TenantDeploymentAccepted"]
        self.assertNotIn("reader_trust", accepted["required"])
        bundle = schemas["TenantReaderTrust"]
        self.assertEqual(accepted["properties"]["reader_trust"], {"$ref": "#/components/schemas/TenantReaderTrust"})
        self.assertFalse(bundle["additionalProperties"])
        self.assertEqual(set(bundle["required"]), {"schema_version", "delivery_generation", "keys"})
        keys = bundle["properties"]["keys"]
        self.assertEqual((keys["minItems"], keys["maxItems"]), (2, 2))
        self.assertFalse(keys["items"]["additionalProperties"])
        self.assertEqual(set(keys["items"]["properties"]), {"kid", "public_key"})
        preview = "/v1/admin/tenant-deployment-operations/{operation}/reader-plan"
        request = body(preview)
        self.assertFalse(request["additionalProperties"])
        self.assertEqual(set(request["properties"]), set(request["required"]))
        self.assertEqual(set(request["required"]), {"request_id", "identity", "environment_default_domain",
                                                   "min_replicas", "max_replicas", "capacity_bytes"})
        self.assertFalse(request["properties"]["identity"]["additionalProperties"])
        reply = paths[preview]["post"]["responses"]["200"]["content"]["application/json"]["schema"]
        self.assertEqual(set(reply["required"]), {"operation_id", "tenant_id", "reader_plan"})
        plan = reply["properties"]["reader_plan"]
        self.assertEqual(plan["properties"]["submission"], submission)
        self.assertEqual(plan["properties"]["stage"]["const"], "reader_plan")
        approve = "/v1/admin/tenant-deployment-operations/{operation}/approve-readers"
        approval = body(approve)
        self.assertFalse(approval["additionalProperties"])
        self.assertEqual(set(approval["required"]), {"reader", "reader_operation_id", "writer_projection_sha256", "approval_draft"})
        self.assertEqual(approval["properties"]["reader"], request)
        self.assertEqual(set(approval["properties"]), set(approval["required"]))
        self.assertTrue({"200", "401", "403", "404", "409", "422", "503"} <= set(paths[approve]["post"]["responses"]))
        # ITEM-010: ready names only the writer app and validator; every file comes from the server's config.
        ready = paths["/v1/admin/tenant-deployment-operations/{operation}/ready"]["post"]
        request = body("/v1/admin/tenant-deployment-operations/{operation}/ready")
        self.assertFalse(request["additionalProperties"])
        self.assertEqual(set(request["properties"]), {"writer_app", "validator"})
        self.assertEqual(set(request["required"]), {"writer_app", "validator"})
        self.assertTrue({"200", "401", "403", "404", "409", "422", "503"} <= set(ready["responses"]))
        report = ready["responses"]["200"]["content"]["application/json"]["schema"]
        self.assertEqual(report["properties"]["activation"]["properties"]["state"]["enum"], ["refused", "eligible"])
        self.assertFalse(report["additionalProperties"])
        self.assertEqual(set(report["required"]), {"operation_id", "proof", "route", "activation"})
        for name, value in (("stage", "writer_observed"), ("admission", "pending"),
                            ("deployable", False), ("activated", False)):
            self.assertEqual(report["properties"][name]["enum"], [value])
        self.assertTrue({"app_resource_id", "revision", "epoch", "claim_receipt_sha256",
                         "generation", "witness_revision", "secret_projection"} <= set(report["properties"]))
        self.assertIn("serving_freshness_unproven", ready["description"])
        for code in ("tenant_deployments_ready_not_configured", "ready_target_unbound", "writer_unbound",
                     "ready_successor_unbound", "seed_successor_capacity_unproven", "readiness_unproven"):
            self.assertIn(code, ready["responses"]["409"]["description"])
        # ITEM-010: the in-process writer stages name only the linked deployment.
        for stage, answer in (("seed-writer", "writer_seed"), ("deliver-writer-key", "writer_key_delivery")):
            path = f"/v1/admin/tenant-deployment-operations/{{operation}}/{stage}"
            request = body(path)
            self.assertFalse(request["additionalProperties"])
            self.assertEqual(request["required"], ["deployment_id"])
            self.assertEqual(set(request["properties"]), {"deployment_id"})
            responses = paths[path]["post"]["responses"]
            self.assertTrue({"200", "400", "401", "403", "409", "422", "503"} <= set(responses), path)
            self.assertIn("deployment_operation_mismatch", responses["409"]["description"])
            report = responses["200"]["content"]["application/json"]["schema"]
            self.assertEqual(report["required"], [answer])
        self.assertIn("create_primitive_unproven", paths[
            "/v1/admin/tenant-deployment-operations/{operation}/deliver-writer-key"]["post"]["responses"]["409"]["description"])
        operation = "/v1/admin/tenant-deployment-operations/{operation}"
        status = paths[operation]["get"]
        self.assertTrue({"200", "400", "401", "403", "404", "409", "503"} <= set(status["responses"]))
        self.assertEqual([(p["name"], p["in"], p["schema"]) for p in status["parameters"]],
                         [(name, "query", {"type": "boolean", "default": False})
                          for name in ("seed_review", "writer_review", "capacity_review", "compute_review")])
        self.assertFalse(any(p.get("required", False) for p in status["parameters"]))
        self.assertNotIn("requestBody", status)
        reply = status["responses"]["200"]["content"]["application/json"]["schema"]
        self.assertEqual(reply["required"], ["operation"])
        self.assertEqual(reply["properties"]["seed_review"], {"$ref": "#/components/schemas/TenantSeedReview"})
        self.assertEqual(reply["properties"]["writer_review"], {"$ref": "#/components/schemas/TenantWriterReview"})
        self.assertEqual(reply["properties"]["capacity_review"], {"$ref": "#/components/schemas/TenantCapacityReview"})
        self.assertEqual(reply["properties"]["compute_review"], {"$ref": "#/components/schemas/TenantComputeReview"})
        self.assertFalse(reply["additionalProperties"])
        self.assertEqual(reply["maxProperties"], 2)  # operation plus at most one review
        compute = schemas["TenantComputeReview"]
        fields = compute["properties"]
        self.assertEqual(set(fields), {"epoch", "qualified", "deployable", "authority_revision", "approval_sha256", "peak"})
        self.assertEqual(fields["epoch"]["const"], 2)
        self.assertIs(fields["qualified"]["const"], False)
        self.assertIs(fields["deployable"]["const"], False)
        self.assertEqual(set(fields["peak"]["properties"]), {"apps", "cores_milli", "memory_mib"})
        for obj in (compute, fields["peak"]):
            self.assertFalse(obj["additionalProperties"])
            self.assertEqual(set(obj["required"]), set(obj["properties"]))
        capacity = schemas["TenantCapacityReview"]
        sizes = capacity["properties"]
        self.assertEqual(set(sizes), {"epoch", "qualified", "deployable", "authority_revision", "approval_sha256",
                                     "emptydir_allowance_bytes", "restore_floor_bytes", "writer_floor_bytes",
                                     "minimum_budget_bytes", "before_download", "before_claim"})
        self.assertIs(sizes["qualified"]["const"], False)
        self.assertIs(sizes["deployable"]["const"], False)
        self.assertEqual(sizes["epoch"]["const"], 2)
        for obj in (capacity, sizes["before_download"], sizes["before_claim"]):
            self.assertFalse(obj["additionalProperties"])
            self.assertEqual(set(obj["required"]), set(obj["properties"]))
        for stage in ("before_download", "before_claim"):
            self.assertEqual(set(sizes[stage]["properties"]), {"additional_bytes", "additional_inodes"})
        writer = schemas["TenantWriterReview"]
        fields = writer["properties"]
        self.assertEqual(set(fields), {"epoch", "deployable", "authority_revision", "approval_draft", "projection_sha256"})
        self.assertEqual(fields["epoch"]["const"], 2)
        self.assertIs(fields["deployable"]["const"], False)
        self.assertEqual(fields["authority_revision"]["pattern"], "^[0-9a-f]{32}$")
        for obj in (writer, fields["approval_draft"], fields["projection_sha256"]):
            self.assertFalse(obj["additionalProperties"])
            self.assertEqual(set(obj["required"]), set(obj["properties"]))
        draft = fields["approval_draft"]["properties"]
        files = fields["projection_sha256"]["properties"]
        self.assertEqual(set(draft), {"app_resource_id", "config_digest", "receipt", "binding_sha256"})
        self.assertEqual(set(files), {"trust.json", "public-keys.json", "control-target.json",
                                     "archive-target.json", "archive-policy.json"})
        for name, field in {**draft, **files}.items():
            if name != "app_resource_id":
                self.assertEqual(field, {"type": "string", "pattern": "^[0-9a-f]{64}$"})
        review = schemas["TenantSeedReview"]
        self.assertEqual(set(review["required"]), {"report", "acknowledgement"})
        acknowledgement = review["properties"]["acknowledgement"]
        self.assertEqual(set(acknowledgement["required"]), {"report_id", "expected_epoch", "expected_revision"})
        self.assertEqual(acknowledgement["properties"]["expected_epoch"]["const"], "1")
        report = review["properties"]["report"]["properties"]
        for obj in (review, review["properties"]["report"], acknowledgement, report["archived"]):
            self.assertFalse(obj["additionalProperties"])
            self.assertEqual(set(obj["required"]), set(obj["properties"]))
        self.assertEqual(report["epoch"]["const"], "1")
        self.assertEqual(report["loss"]["const"], {"kind": "unknown"})
        sequence = report["archived"]["properties"]["sequence"]
        self.assertEqual(sequence["type"], "string")
        self.assertEqual(sequence["x-maximum"], str(2**64 - 1))
        self.assertNotRegex("01", sequence["pattern"])
        # ITEM-023: the list is GET-only, paged by limit and an exclusive after.
        listing = "/v1/admin/tenant-deployment-operations"
        self.assertIn((listing, "get"), served)
        self.assertEqual(set(paths[listing]), {"get"})
        listed = paths[listing]["get"]
        self.assertTrue({"200", "400", "401", "403", "409", "503"} <= set(listed["responses"]))
        self.assertEqual(listed["responses"]["200"]["content"]["application/json"]["schema"],
                         {"$ref": "#/components/schemas/TenantDeploymentOperationPage"})
        page = schemas["TenantDeploymentOperationPage"]
        self.assertFalse(page["additionalProperties"])
        self.assertEqual(set(page["required"]), {"operations", "next_after"})
        self.assertEqual(page["properties"]["operations"]["items"],
                         {"$ref": "#/components/schemas/TenantDeploymentOperation"})
        next_after = page["properties"]["next_after"]
        self.assertIn({"type": "null"}, next_after["anyOf"])
        self.assertEqual(next_after["anyOf"][0]["pattern"],
                         "^v1\\.[A-Za-z0-9_-]*\\.[0-9a-f]{32}$")
        query = {p["name"]: p["schema"] for p in listed["parameters"] if p["in"] == "query"}
        self.assertEqual(set(query), {"limit", "after"})
        self.assertEqual((query["limit"]["minimum"], query["limit"]["maximum"],
                          query["limit"]["default"]), (1, 100, 50))
        self.assertEqual(query["after"]["maxLength"], 16384)
        self.assertEqual(
            {item["pattern"] for item in query["after"]["oneOf"]},
            {"^[0-9a-f]{32}$", "^v1\\.[A-Za-z0-9_-]*\\.[0-9a-f]{32}$"},
        )
        acting = operation + "/{action}"
        self.assertEqual(body(acting), action)
        self.assertTrue({"200", "401", "403", "404", "409", "422", "503"}
                        <= set(paths[acting]["post"]["responses"]))
        # DD-002: issue and replace refuse to mint over plain HTTP with 403
        # insecure_transport, and the action's 403 says so.
        forbidden = paths[acting]["post"]["responses"]["403"]["description"]
        for named in ("insecure_transport", "issue-credentials", "replace-credentials",
                      "issue-application-key", "replace-application-key"):
            self.assertIn(named, forbidden)
        # DD-009 decision 23(a): a transfer is cancelled only from the command
        # line, so the action's 409 names the refusal of its cancel here.
        self.assertIn("transfer_cli_only",
                      paths[acting]["post"]["responses"]["409"]["description"])
        self.assertIn("pending_validation_read_only",
                      paths[acting]["post"]["responses"]["409"]["description"])
        # The action enum is exactly the verbs the handler parses.
        verbs = set(re.findall(r'Self::\w+ => "([a-z-]+)"',
                               (ROOT / "src" / "server" / "tenant_provisioning" / "admin.rs")
                               .read_text(encoding="utf-8")))
        self.assertEqual(verbs, {"resume", "cancel", "issue-credentials", "acknowledge-delivery",
                                 "replace-credentials", "issue-application-key",
                                 "replace-application-key", "rollback", "release"})
        result = paths[acting]["post"]["responses"]["200"]["content"]["application/json"]["schema"]
        self.assertEqual(set(result["properties"]["action"]["enum"]), verbs)
        observed = schemas["TenantDeploymentOperation"]["properties"]["observed"]
        for field in (result, observed):
            self.assertEqual(set(field["properties"]["application_key"]["properties"]),
                             {"generation", "credential_id"})
        for code in ("application_key_unavailable", "application_key_stale"):
            self.assertIn(code, paths[acting]["post"]["responses"]["409"]["description"])
        parameters = paths[acting].get("parameters", []) + paths[acting]["post"].get(
            "parameters", [])
        (declared,) = [p for p in parameters if p["name"] == "action"]
        self.assertEqual(set(declared["schema"]["enum"]), verbs)
        # Request schemas are strict and require what the handler requires.
        self.assertFalse(schemas["TenantDeploymentSubmission"]["additionalProperties"])
        self.assertEqual(set(schemas["TenantDeploymentSubmission"]["required"]),
                         {"idempotency_key", "request"})
        kinds = {variant["properties"]["kind"]["const"]
                 for variant in schemas["TenantDeploymentSubmission"]["properties"]["request"]
                 ["oneOf"]}
        self.assertEqual(kinds, {"create", "set_readers", "migrate", "retire"})
        self.assertFalse(schemas["TenantDeploymentAction"]["additionalProperties"])
        self.assertEqual(set(schemas["TenantDeploymentAction"]["required"]), {
            "idempotency_key", "expected_operation_generation", "expected_lifecycle_generation",
        })
        view = schemas["TenantDeploymentOperation"]
        self.assertTrue({"operation_id", "kind", "tenant_id", "phase", "next_step",
                         "operation_generation", "lifecycle_generation", "receipt_digest",
                         "observed"} <= set(view["required"]))
        self.assertEqual(set(view["properties"]["phase"]["enum"]), {
            "accepted", "reserved", "cancelling", "activated", "succeeded", "cancelled",
            "retired",
        })


if __name__ == "__main__":
    unittest.main()
