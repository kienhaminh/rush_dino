-- Removes the runnable-Environments module: Environments and their services, and the
-- isolated workspaces, workspace diffs and integrations that lived beside them.
DROP TABLE command_workspace_integration_files;
DROP TABLE command_workspace_integrations;
DROP TABLE command_workspace_diffs;
DROP TABLE command_isolated_workspaces;
DROP TABLE workflow_environment_services;
DROP TABLE workflow_environments;
