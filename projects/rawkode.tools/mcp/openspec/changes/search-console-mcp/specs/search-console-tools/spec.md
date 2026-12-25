## ADDED Requirements

### Requirement: Sites can be listed
`search_console_sites` SHALL return each Search Console property the credential can read, with its permission level, and SHALL take no input.

#### Scenario: Property is shared with the service account
- **WHEN** the service account has been added to the property
- **THEN** the property's URL and permission level are listed

#### Scenario: Nothing is shared
- **WHEN** the service account has no properties
- **THEN** the list is empty and the message says to add the account in Search Console

### Requirement: Search analytics can be queried
`search_console_query` SHALL return clicks, impressions, click-through rate and average position for each row of the requested dates, dimensions and filters, for the configured property unless another readable one is named. It SHALL default to `dataState` `final`, a row limit of 1,000 and a start row of 0, SHALL refuse a limit above 25,000, and SHALL say when there may be more rows.

#### Scenario: By page
- **WHEN** a 28-day range is asked for with the `page` dimension
- **THEN** each row has the page URL as its key and its four numbers

#### Scenario: More rows than the limit
- **WHEN** the rows returned equal the row limit
- **THEN** the answer says there may be more, and a later call with `startRow` continues

#### Scenario: Partial days
- **WHEN** no data state is given
- **THEN** only finalised days are returned

### Requirement: The limits of the numbers are stated
The tool description SHALL say that rows are the top rows and a sum over queries can be lower than a page's total, that totals come from a request without the `query` dimension, that dates are Pacific Time, and that position is an average where lower is better. The tool SHALL NOT average position across rows.

#### Scenario: A caller needs a page's total
- **WHEN** the description is read
- **THEN** it says to ask by `page` without `query`

### Requirement: Nothing writes
Both tools SHALL be read-only, and the Worker SHALL call only Search Console's read endpoints.

#### Scenario: A write is attempted
- **WHEN** a call would need a write scope or method
- **THEN** there is no tool and the Worker's credential has no scope for it
