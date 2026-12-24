# Turns what `cargo test` printed into a table for a run's summary page.
/^test .* \.\.\. / {
    name = $0
    sub(/^test /, "", name)
    result = name
    sub(/ \.\.\. .*/, "", name)
    sub(/.* \.\.\. /, "", result)
    if (result ~ /^ok/) {
        passed++
        rows = rows "| :white_check_mark: Passed | `" name "` |\n"
    } else if (result ~ /^ignored/) {
        skipped++
        rows = rows "| :fast_forward: Skipped | `" name "` |\n"
    } else {
        failed++
        failures = failures "| :x: Failed | `" name "` |\n"
    }
}
END {
    print "## Unit tests\n"
    if (!(passed + failed + skipped)) {
        print "No tests ran. The log of the steps before says why."
        exit
    }
    printf "%d passed, %d failed", passed, failed
    if (skipped) printf ", %d skipped", skipped
    print "\n\n| Result | Test |\n| --- | --- |"
    printf "%s%s", failures, rows
}
