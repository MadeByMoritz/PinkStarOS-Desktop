# Komet shell integration for zsh.
#
# Komet starts zsh with ZDOTDIR pointing to a directory whose .zshenv and
# .zshrc source this file's helpers; the user's own files are loaded
# from KOMET_USER_ZDOTDIR first and are not changed. See komet.bash for
# the prompt styles.

__komet_urlencode() {
    emulate -L zsh
    local LC_ALL=C s=$1 out= c i
    for ((i = 1; i <= ${#s}; i++)); do
        c=$s[i]
        case $c in
            [a-zA-Z0-9/._~-]) out+=$c ;;
            *) out+=$(printf '%%%02X' "'$c") ;;
        esac
    done
    print -rn -- $out
}

__komet_precmd() {
    local st=$?
    print -n "\e]133;D;$st\e\\"
    print -n "\e]7;file://${HOST}$(__komet_urlencode $PWD)\e\\"
}

__komet_preexec() {
    print -n "\e]133;C\e\\"
}

autoload -Uz add-zsh-hook
add-zsh-hook precmd __komet_precmd
add-zsh-hook preexec __komet_preexec
setopt prompt_subst

() {
    local user='%B%F{#ff3d81}'
    [[ $EUID -eq 0 ]] && user='%B%F{15}%K{1}'
    local start=$'%{\e]133;A\e\\%}' end=$'%{\e]133;B\e\\%}'
    local sign='%(?.%{'$'\e[0;2m''%}.%{'$'\e[0;1;31m''%})%(!.#.\$)%{'$'\e[0m''%}'
    local dim=$'%{\e[0;2m%}' path=$'%{\e[0;97m%}'
    case ${KOMET_PROMPT-pinkstar} in
        classic) PROMPT="${start}${user}%n@%m%b%f%k${dim}:${path}%~${sign} ${end}" ;;
        *) PROMPT="${start}${user}%n%b%f%k${dim}:${path}%~${sign} ${end}" ;;
    esac
}

if [[ ${KOMET_PROMPT-pinkstar} == pinkstar ]]; then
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
    (( ${+aliases[ls]} )) || alias ls='ls --color=auto'
    (( ${+aliases[grep]} )) || alias grep='grep --color=auto'
fi
