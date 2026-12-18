use crate::*;

pub(crate) fn cmd_completions(shell: Shell, output_dir: Option<&str>) -> Result<(), AppError> {
    let mut cmd = Cli::command().after_help(root_after_help());
    let name = cmd.get_name().to_string();

    match output_dir {
        Some(dir) => {
            let dir_path = std::path::Path::new(dir);
            if !dir_path.is_dir() {
                return Err(AppError::Other(anyhow::anyhow!(
                    "Output directory does not exist: {}",
                    dir
                )));
            }
            let file_name = match shell {
                Shell::Bash => format!("{}.bash", name),
                Shell::Zsh => format!("_{}", name),
                Shell::Fish => format!("{}.fish", name),
                Shell::PowerShell => format!("{}.ps1", name),
                Shell::Elvish => format!("{}.elv", name),
                _ => format!("{}.sh", name),
            };
            let file_path = dir_path.join(&file_name);
            let mut file = std::fs::File::create(&file_path).map_err(|e| {
                AppError::Other(anyhow::anyhow!(
                    "Failed to create file: {}: {}",
                    file_path.display(),
                    e
                ))
            })?;
            generate(shell, &mut cmd, name, &mut file);
            println!(
                "Generated {} completions in: {}",
                shell,
                file_path.display()
            );
        }
        None => {
            let mut stdout = std::io::stdout();
            generate(shell, &mut cmd, name, &mut stdout);
        }
    }
    Ok(())
}
