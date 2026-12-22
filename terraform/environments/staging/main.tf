terraform {
  required_version = ">= 1.5"

  # Partial backend config: the bucket is supplied at init time so the
  # account ID is never hardcoded (a literal placeholder would be sent to
  # S3 as-is). Locking is always on via dynamodb_table; state path is fixed
  # per environment by `key`. See terraform/README.md "Initialize Terraform Backend".
  #   terraform init -backend-config="bucket=payraider-terraform-state-<ACCOUNT_ID>"
  backend "s3" {
    key            = "staging/terraform.tfstate"
    region         = "us-east-1"
    dynamodb_table = "terraform-locks"
    encrypt        = true
  }

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 5.0"
    }
  }
}

provider "aws" {
  region = var.aws_region

  default_tags {
    tags = {
      Environment = var.environment
      Project     = "payraider"
      ManagedBy   = "terraform"
      CreatedAt   = timestamp()
    }
  }
}

# Get account ID and ECR repositories
data "aws_caller_identity" "current" {}
data "aws_ecr_repository" "backend" {
  name = "payraider-backend"
}

data "aws_s3_bucket" "db_backups" {
  bucket = "payraider-db-backups-${data.aws_caller_identity.current.account_id}"
}

# ============================================================================
# NETWORKING (2 AZs, Multi-AZ ready)
# ============================================================================

module "networking" {
  source = "../../modules/networking"

  vpc_cidr                = var.vpc_cidr
  environment             = var.environment
  enable_nat_per_az       = false  # Single NAT for cost (can enable for HA)
  enable_vpc_flow_logs    = true   # Enable for staging compliance
  azs                     = 2      # 2 AZs for staging
}

# ============================================================================
# DATABASE: none provisioned here. The backend is SQLite-only
# (docs/adr/0001-sqlite-vs-postgres.md) -- there is no RDS instance to
# manage. The SQLite file lives on the EFS volume mounted into the ECS
# task (see module.compute / EFS wiring below).
# ============================================================================

# ============================================================================
# CACHING (Redis - single node for staging)
# ============================================================================

module "caching" {
  source = "../../modules/caching"

  cache_subnet_group_name = "payraider-cache-${var.environment}"
  cache_subnet_ids        = module.networking.private_db_subnet_ids
  security_group_ids      = [module.networking.security_group_redis_id]

  cluster_id               = "payraider-${var.environment}"
  node_type               = "cache.t3.small"
  num_cache_nodes         = 1
  engine_version          = "7.0"
  automatic_failover_enabled = false
  snapshot_retention_limit = 7

  environment = var.environment

  depends_on = [module.networking]
}

# ============================================================================
# LOAD BALANCING (ALB with HTTPS)
# ============================================================================

module "load_balancing" {
  source = "../../modules/load_balancing"

  name               = "payraider-alb-${var.environment}"
  internal           = false
  load_balancer_type = "application"
  subnets            = module.networking.public_subnet_ids
  security_groups    = [module.networking.security_group_alb_id]

  target_group_name = "payraider-targets-${var.environment}"
  target_port       = 8080

  # ACM certificate (create manually first)
  certificate_arn = "arn:aws:acm:${var.aws_region}:${data.aws_caller_identity.current.account_id}:certificate/REPLACE_WITH_CERT_ID"
  domain_name     = "staging-api.payraider.com"

  # Logging disabled for cost
  enable_logs = false

  # Blue-green deployment: creates green target group + test listener
  enable_blue_green = true

  environment = var.environment

  depends_on = [module.networking]
}

# ============================================================================
# COMPUTE - ECS CLUSTER
# ============================================================================

module "compute" {
  source = "../../modules/compute/ecs"

  cluster_name    = "payraider-${var.environment}"
  container_image = "${data.aws_ecr_repository.backend.repository_url}:latest"
  container_port  = 8080
  container_cpu   = 512
  container_memory = 1024

  # Fargate configuration (serverless - cost optimized for staging)
  launch_type     = "FARGATE"
  enable_fargate  = true

  # Pinned to 1: SQLite permits exactly one writer, and there is no
  # shared storage that would let two task replicas safely share one
  # database file. Do not raise this above 1 without first adding a
  # real multi-writer story (Postgres migration) -- see ADR 0001,
  # "Revisit this decision when... horizontal scaling of the backend
  # becomes a requirement."
  desired_count = 1
  min_size      = 1
  max_size      = 1

  subnets         = module.networking.private_app_subnet_ids
  vpc_id          = module.networking.vpc_id
  litestream_bucket_name = data.aws_s3_bucket.db_backups.id
  security_groups = [module.networking.security_group_backend_id]
  target_group_arn = module.load_balancing.target_group_arn

  # Blue-green deployment: switches to CODE_DEPLOY controller
  enable_blue_green = true

  # Configuration
  vault_addr = var.vault_addr
  db_url     = "sqlite:///data/payraider.db"
  redis_url  = module.caching.redis_connection_string

  environment         = var.environment
  log_retention_days = 14
  enable_auto_scaling = false
  cpu_target_percentage = 70

  depends_on = [module.load_balancing, module.caching]
}

# ============================================================================
# CODEDEPLOY (Blue-Green Deployment)
# ============================================================================

module "codedeploy" {
  source = "../../modules/codedeploy"

  cluster_name                  = module.compute.cluster_name
  service_name                  = module.compute.service_name
  listener_arn                  = module.load_balancing.https_listener_arn
  test_listener_arn             = module.load_balancing.test_listener_arn
  target_group_blue_name        = module.load_balancing.target_group_name
  target_group_green_name       = module.load_balancing.target_group_green_name
  deployment_config_name        = "CodeDeployDefault.ECSAllAtOnce"
  alb_arn_suffix                = module.load_balancing.alb_arn_suffix
  target_group_blue_arn_suffix  = module.load_balancing.target_group_arn_suffix
  target_group_green_arn_suffix = module.load_balancing.target_group_green_arn_suffix
  environment                   = var.environment

  depends_on = [module.compute]
}

# ============================================================================
# VAULT INTEGRATION
# ============================================================================

module "vault" {
  source = "../../modules/vault"

  vault_addr  = var.vault_addr
  environment = var.environment
}

# ============================================================================
# MONITORING (Standard for staging)
# ============================================================================

module "monitoring" {
  source = "../../modules/monitoring"

  cluster_name = module.compute.cluster_name

  log_group_names = {
    ecs = module.compute.log_group_name
  }

  alarm_email      = var.alarm_email
  enable_dashboard = true
  enable_alarms    = true

  environment = var.environment
}

# ============================================================================
# OUTPUTS
# ============================================================================

output "alb_dns_name" {
  description = "ALB DNS name for Route53"
  value       = module.load_balancing.alb_dns_name
}

output "redis_endpoint" {
  description = "Redis endpoint"
  value       = module.caching.primary_endpoint
}

output "vault_secret_paths" {
  description = "Vault secret paths"
  value       = module.vault.vault_secret_paths
}

output "codedeploy_app_name" {
  description = "CodeDeploy application name"
  value       = module.codedeploy.app_name
}

output "codedeploy_deployment_group_name" {
  description = "CodeDeploy deployment group name"
  value       = module.codedeploy.deployment_group_name
}

output "cost_estimate" {
  description = "Estimated monthly cost for staging (Fargate - cost optimized)"
  value = {
    alb                  = "$20/month"
    nat_gateway          = "$30/month"
    fargate_vcpu_hours   = "$12/month"  # ~300 vCPU-hours @ $0.04/vCPU-hour
    fargate_memory_hours = "$8/month"   # ~400 GB-hours @ $0.008/GB-hour
    efs_storage          = "~$1/month"  # SQLite file is tiny relative to RDS
    redis_cache          = "$20/month"
    data_transfer        = "$10/month"
    cloudwatch_logs      = "$5/month"
    total_monthly        = "~$96/month"
    savings_vs_ec2       = "~$80/month (39% savings from Fargate migration)"
  }
}

