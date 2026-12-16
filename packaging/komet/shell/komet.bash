# Komet shell integration for bash.
#
# Komet starts bash with this file as --rcfile. It first loads what a
# login shell would load, so nothing of the user's setup is lost and no
# file of the user is changed, then sets the prompt chosen in Komet:
#   KOMET_PROMPT=pinkstar   user:~$            (default)
#   KOMET_PROMPT=classic    user@host:~$
# With the style "system" Komet does not use this file at all.
# It also reports the working directory (OSC 7) and marks prompts
# (OSC 133), which new tabs and prompt navigation use.

if [ -r /etc/profile ]; then . /etc/profile; fi
for __komet_f in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
    if [ -r "$__komet_f" ]; then
        . "$__komet_f"
        break
    fi
done
unset __komet_f
# Only interactive shells get a prompt.
case $- in
    *i*) ;;
    *) return ;;
esac

__komet_urlencode() {
    local LC_ALL=C s=$1 out= c i
    for ((i = 0; i < ${#s}; i++)); do
        c=${s:i:1}
        case $c in
            [a-zA-Z0-9/._~-]) out+=$c ;;
            *) printf -v c '%%%02X' "'$c"; out+=$c ;;
        esac
    done
    printf '%s' "$out"
}

__komet_precmd() {
    local status=$?
    # End of the previous command with its exit status, then the
    # working directory.
    printf '\033]133;D;%s\033\\' "$status"
    printf '\033]7;file://%s%s\033\\' "${HOSTNAME-}" "$(__komet_urlencode "$PWD")"
    # A failed command colours the prompt sign.
    if [ "$status" -eq 0 ]; then
        __komet_sign=$__komet_sign_ok
    else
        __komet_sign=$__komet_sign_fail
    fi
    return "$status"
}

__komet_setup() {
    local reset='\[\033[0m\]' dim='\[\033[0;2m\]' path='\[\033[0;97m\]'
    local user='\[\033[0;1;38;2;255;61;129m\]'
    local start='\[\033]133;A\033\\\]' end='\[\033]133;B\033\\\]'
    if [ "${EUID:-$(id -u)}" -eq 0 ]; then
        # Root stands out: white on red.
        user='\[\033[0;1;97;41m\]'
    fi
    # These are expanded when the prompt is printed, after bash has
    # decoded its own escapes, so they carry the raw bytes: \001 and
    # \002 tell readline that the colour takes no room.
    __komet_sign_ok=$'\001\033[0;2m\002'
    __komet_sign_fail=$'\001\033[0;1;31m\002'
    __komet_sign=$__komet_sign_ok
    case ${KOMET_PROMPT-pinkstar} in
        classic)
            PS1="${start}${user}\\u@\\h${dim}:${path}\\w\${__komet_sign}\\\$${reset} ${end}"
            ;;
        *)
            PS1="${start}${user}\\u${dim}:${path}\\w\${__komet_sign}\\\$${reset} ${end}"
            ;;
    esac
    PS0='\033]133;C\033\\'
    case ";${PROMPT_COMMAND-};" in
        *";__komet_precmd;"*) ;;
        *) PROMPT_COMMAND="__komet_precmd${PROMPT_COMMAND:+;$PROMPT_COMMAND}" ;;
    esac
}
__komet_setup
unset -f __komet_setup

if [ "${KOMET_PROMPT-pinkstar}" = pinkstar ]; then
    # File colours from the terminal's palette, so they follow its scheme:
    # folders blue, links cyan, programs green, archives yellow, pictures
    # and media violet, broken links red.
    LS_COLORS='rs=0:di=1;34:ln=36:mh=0:pi=33:so=35:do=35:bd=33;1:cd=33;1:or=1;31:mi=1;31:su=97;41:sg=30;43:ca=0:tw=30;42:ow=34;42:st=97;44:ex=1;32'
    for __komet_e in tar tgz gz bz2 xz zst zip 7z rar deb rpm iso jar lz lzma tbz2 txz; do
        LS_COLORS+=":*.$__komet_e=33"
    done
    for __komet_e in png jpg jpeg gif bmp webp svg tif tiff ico avif heic xcf mp4 mkv webm mov avi; do
        LS_COLORS+=":*.$__komet_e=35"
    done
    for __komet_e in mp3 flac ogg opus wav m4a; do
        LS_COLORS+=":*.$__komet_e=36"
    done
    unset __komet_e
    export LS_COLORS
    alias ls >/dev/null 2>&1 || alias ls='ls --color=auto'
    alias grep >/dev/null 2>&1 || alias grep='grep --color=auto'
fi
