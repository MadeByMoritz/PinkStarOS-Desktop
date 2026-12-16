# Komet shell integration for fish, loaded with `fish --init-command`.
# The user's configuration is read by fish as usual and is not changed.
# See komet.bash for the prompt styles.

function __komet_osc7 --on-variable PWD
    printf '\e]7;file://%s%s\e\\' $hostname (string escape --style=url -- $PWD)
end
__komet_osc7

function __komet_preexec --on-event fish_preexec
    printf '\e]133;C\e\\'
end

function __komet_postexec --on-event fish_postexec
    printf '\e]133;D;%s\e\\' $status
end

function fish_prompt
    set -l last $status
    set -l user (set_color --bold ff3d81)
    if fish_is_root_user
        set user (set_color --bold brwhite --background red)
    end
    set -l sign '$'
    fish_is_root_user; and set sign '#'
    set -l sign_color (set_color normal)(set_color --dim)
    test $last -ne 0; and set sign_color (set_color normal)(set_color --bold red)
    set -l dim (set_color normal)(set_color --dim)
    set -l path (set_color normal)(set_color brwhite)
    set -l where (string replace -r "^$HOME(\$|/)" '~$1' -- $PWD)
    printf '\e]133;A\e\\'
    if test "$KOMET_PROMPT" = classic
        printf '%s%s@%s%s:%s%s%s%s%s ' $user $USER $hostname $dim $path $where $sign_color $sign (set_color normal)
    else
        printf '%s%s%s:%s%s%s%s%s ' $user $USER $dim $path $where $sign_color $sign (set_color normal)
    end
    printf '\e]133;B\e\\'
end

if test "$KOMET_PROMPT" != classic
    set -gx LS_COLORS 'rs=0:di=1;34:ln=36:mh=0:pi=33:so=35:do=35:bd=33;1:cd=33;1:or=1;31:mi=1;31:su=97;41:sg=30;43:ca=0:tw=30;42:ow=34;42:st=97;44:ex=1;32'
    for e in tar tgz gz bz2 xz zst zip 7z rar deb rpm iso jar lz lzma tbz2 txz
        set -gx LS_COLORS "$LS_COLORS:*.$e=33"
    end
    for e in png jpg jpeg gif bmp webp svg tif tiff ico avif heic xcf mp4 mkv webm mov avi
        set -gx LS_COLORS "$LS_COLORS:*.$e=35"
    end
    for e in mp3 flac ogg opus wav m4a
        set -gx LS_COLORS "$LS_COLORS:*.$e=36"
    end
end
