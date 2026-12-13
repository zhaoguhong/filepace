# Only this first startup file lives in Filepace's private directory.
# Let zsh find the user's profile, interactive and login files normally.
unset ZDOTDIR
# macOS sets PS1 in /etc/zshrc after reading the inherited environment.
# Wait for the user's own startup scripts before checking that exact default.
_filepace_default_prompt() {
    precmd_functions=( "${(@)precmd_functions:#_filepace_default_prompt}" )
    unfunction _filepace_default_prompt
    if [[ -z ${NO_COLOR-} && $PS1 == '%n@%m %1~ %# ' ]]; then
        PS1='%F{green}%n@%m%f %F{blue}%1~%f %F{magenta}%#%f '
    fi
}
precmd_functions+=(_filepace_default_prompt)

if [[ -r "$HOME/.zshenv" ]]; then
    builtin source "$HOME/.zshenv"
fi
