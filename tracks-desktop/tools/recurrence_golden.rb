# Generates tests/golden/recurrence.tsv from the Rails recurrence code.
#
# The Rust engine in crates/tracks-core/src/recurrence.rs is a port of
# app/models/recurring_todos/*_recurrence_pattern.rb. This script records what
# the Ruby code actually produces, so the port can be checked against it:
#
#   cd <tracks repo root>
#   bin/rails runner -e test tracks-desktop/tools/recurrence_golden.rb \
#     > tracks-desktop/tests/golden/recurrence.tsv
#   cd tracks-desktop && cargo test -p tracks-core --test golden -- --ignored
#
# It needs a working Rails test environment (Ruby, bundle install, and a
# config/database.yml and config/site.yml), but writes nothing to the database.
#
# NOTE: this script has not been run yet. It was written without a Ruby
# installation to hand; expect to fix small mistakes the first time.
#
# Each case is one pattern, a "now", and an optional start date. The pattern's
# next date is taken with no previous todo, then fed back in as the previous
# date, STEPS times. Output is one line per step, tab separated:
#
#   period interval only_work_days weekdays by_weekday day_of_month month
#   ordinal weekday start_from now previous next
#
# "-" stands for nil. Date-times are wall-clock values, YYYY-MM-DDTHH:MM:SS.
# Everything runs in UTC so wall-clock and absolute time coincide.

include ActiveSupport::Testing::TimeHelpers

STEPS = 40
Time.zone = "UTC"

def fmt(value)
  case value
  when nil then "-"
  when true then "1"
  when false then "0"
  when Time, ActiveSupport::TimeWithZone, DateTime then value.strftime("%Y-%m-%dT%H:%M:%S")
  else value.to_s
  end
end

# Desktop column names on the left, mapped to the Rails columns.
def rails_attributes(c)
  attrs = {
    recurring_period: c[:period],
    only_work_days: c[:only_work_days] || false,
    every_day: c[:weekdays],
    recurrence_selector: nil,
    every_other1: nil, every_other2: nil, every_other3: nil, every_count: nil,
  }
  case c[:period]
  when "daily", "weekly"
    attrs[:every_other1] = c[:interval]
  when "monthly"
    attrs[:recurrence_selector] = c[:by_weekday] ? 1 : 0
    attrs[:every_other1] = c[:day_of_month]
    attrs[:every_other2] = c[:interval]
    attrs[:every_other3] = c[:ordinal]
    attrs[:every_count] = c[:weekday]
  when "yearly"
    attrs[:recurrence_selector] = c[:by_weekday] ? 1 : 0
    attrs[:every_other1] = c[:day_of_month]
    attrs[:every_other2] = c[:month]
    attrs[:every_other3] = c[:ordinal]
    attrs[:every_count] = c[:weekday]
  end
  attrs
end

def run_case(c)
  now = Time.zone.parse(c[:now])
  start_from = c[:start_from] && Time.zone.parse(c[:start_from])
  travel_to now do
    rt = RecurringTodo.new(rails_attributes(c).merge(
      description: "golden", target: "due_date", ends_on: "no_end_date",
      show_always: true, start_from: start_from
    ))
    previous = nil
    STEPS.times do
      # A fresh pattern each step: RecurringTodo#pattern rebuilds it anyway.
      next_date = rt.pattern.get_next_date(previous)
      puts [
        c[:period], c[:interval], c[:only_work_days] || false, c[:weekdays],
        c[:by_weekday] || false, c[:day_of_month], c[:month], c[:ordinal], c[:weekday],
        start_from, now, previous, next_date
      ].map { |v| fmt(v) }.join("\t")
      # The app feeds back the due date, which is the next date at midnight.
      previous = next_date.at_midnight
    end
  end
end

NOWS = ["2026-03-11T15:30:45", "2024-01-31T00:00:00", "2027-12-31T23:59:59"]

patterns = []
[1, 2, 3, 7, 14].each { |n| patterns << { period: "daily", interval: n } }
patterns << { period: "daily", interval: 1, only_work_days: true }
[1, 2, 3].each do |n|
  ["smtwtfs", " m w f ", "s     s", "   w   ", "s      ", "      s", " mtwtf "].each do |mask|
    patterns << { period: "weekly", interval: n, weekdays: mask }
  end
end
[1, 2, 3, 6, 12].each do |n|
  [1, 8, 15, 28, 29, 30, 31].each do |day|
    patterns << { period: "monthly", interval: n, day_of_month: day }
  end
  [1, 2, 3, 4, 5].each do |ordinal|
    [0, 1, 3, 5, 6].each do |weekday|
      patterns << { period: "monthly", interval: n, by_weekday: true, ordinal: ordinal, weekday: weekday }
    end
  end
end
[1, 2, 6, 12].each do |month|
  [1, 8, 28, 29, 30, 31].each do |day|
    patterns << { period: "yearly", month: month, day_of_month: day }
  end
  [1, 2, 5].each do |ordinal|
    [0, 3, 6].each do |weekday|
      patterns << { period: "yearly", month: month, by_weekday: true, ordinal: ordinal, weekday: weekday }
    end
  end
end

patterns.each do |pattern|
  NOWS.each do |now|
    run_case(pattern.merge(now: now))
  end
  # A start date in the past and one in the future, against the first "now".
  run_case(pattern.merge(now: NOWS[0], start_from: "2008-01-01T00:00:00"))
  run_case(pattern.merge(now: NOWS[0], start_from: "2026-07-04T00:00:00"))
end
