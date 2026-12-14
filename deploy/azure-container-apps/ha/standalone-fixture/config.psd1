# Standalone ACA writer/reader maintenance fixture (TEST-ONLY, synthetic data).
# prepare.ps1 fills the parameters marked "set by prepare.ps1" and writes the
# rendered driver config to <OutDir>\driver.psd1. Nothing here names production.
# A rerun needs a new DeploymentId, app/Job names and Blob prefixes: a second
# writer against an existing authority is refused by design.
@{
    EnableHa = $true; AllowUnqualifiedWriterStorage = $true; EnableReaders = $true
    SubscriptionId = '82506e98-9fdb-41f5-ab67-031005041a26'
    ResourceGroup = 'vlite-ha-delivery-1212-46b476'
    Location = 'REPLACE-set-by-prepare.ps1'
    DeploymentId = 'ha-sa-46b476'
    Environment = 'vlite-ha-env-46b476'
    SubnetId = 'REPLACE-set-by-prepare.ps1'
    GatewayName = 'ha-sa-gw-46b476'; WriterName = 'ha-sa-w-46b476'; ReaderName = 'ha-sa-r-46b476'
    # The fixture's OWN NFS share and environment storage mapping, both set by
    # prepare.ps1 -NfsShareName/-NfsStorageName. Never the existing
    # maintenance-qualification share or maintenance-nfs mapping.
    StorageAccount = 'vlitehanfs121246b476'; ShareName = 'REPLACE-set-by-prepare.ps1'
    WriterStorageName = 'REPLACE-set-by-prepare.ps1'; WriterStorageType = 'NfsAzureFile'
    Image = 'REPLACE-set-by-prepare.ps1'
    ImageRegistryServer = 'vlitehaq121346b476.azurecr.io'
    WorkloadProfileName = 'Consumption'
    GatewayMinReplicas = 2; GatewayMaxReplicas = 4; GatewayHttpConcurrency = 5
    ReaderMinReplicas = 1; ReaderMaxReplicas = 3; ReaderHttpConcurrency = 5
    ReaderCapacityBytes = 1073741824; ReaderStalenessBoundMs = 10000; ReaderPollIntervalMs = 100
    SCtlMs = 5000; PollIntervalMs = 100; EnvelopeLifetimeMs = 1000; MaxLifetimeMs = 1000
    SkewMs = 100; ReadinessPropagationMs = 1000; DrainTimeoutMs = 1000; SafetyMarginMs = 1000
    GatewayTerminationGracePeriodSeconds = 4; WriterTerminationGracePeriodSeconds = 4
    ReaderTerminationGracePeriodSeconds = 4
    GatewayStartupBudgetSeconds = 100; WriterStartupBudgetSeconds = 100; ReaderStartupBudgetSeconds = 100
    WriterStopBudgetMs = 1000; ReaderStopBudgetMs = 1000
    MaxRequestBytes = 1048576; MaxInFlight = 256; UpstreamTimeoutMs = 30000; MaxBuckets = 10000
    SecretGeneration = 1; ActiveKid = 'ha-sa-k1'
    # The gateway signs reader reads for the route's audience, and a reader
    # serves only records naming its own trust audience: the two must match.
    WriterAudience = 'ha-sa-tenant'; ReaderAudience = 'ha-sa-tenant'
    TimeoutSeconds = 900
    ControlTargetFile = '/run/vlite/control-target.json'; ControlObject = 'control.json'
    SigningKeyFile = '/run/vlite/signing-key'; PublicKeyBundleFile = '/run/vlite/public-keys.json'
    ReaderTargetFile = '/run/vlite/archive-target.json'; FollowerDir = '/data'
    MaintenanceJobName = 'ha-sa-maint'; MaintenanceCpu = 1; MaintenanceMemory = '2Gi'
    MaintenanceWindow = '00:00-23:59'; MaintenanceSchedule = '*/15 * * * *'
    # Fixture-only keys (removed from the driver config by prepare.ps1).
    BootstrapJobName = 'ha-sa-boot'
    IdentityName = 'ha-maint-live-46b476'
    IdentityClientId = '7d379559-fb65-423f-a999-7cf67f1749b8'
    BlobAccount = 'vlitehablob121346b476'
    ArchiveContainer = 'maintenance-data'; ArchiveCoordinationContainer = 'maintenance-coordination'
    ArchivePrefix = 'ha/standalone/ha-sa-46b476/tenant/'
    ControlContainer = 'maintenance-data'; ControlCoordinationContainer = 'maintenance-coordination'
    ControlPrefix = 'ha/standalone/ha-sa-46b476/control/'
}
