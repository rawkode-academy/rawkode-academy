## ADDED Requirements

### Requirement: Rich editing nodes

`tartan-ui@2` SHALL include `split` (content beside an aside) and `compose` (a new entity's title, body and property pickers), and the optional fields `heading.onSave` with `name` (a heading edited in place), `link.dialog` and `link.shortcut`, `propertyEditor.layout` (`panel` or `sidebar`), `markdownEditor.variant` (`document` or `composer`) with `submitText`, and timeline items' `icon` and `variant`. A document without them SHALL render as before.

#### Scenario: A property saved on its own

- **WHEN** a person who may run a sidebar `propertyEditor`'s `onChange` picks a new value for one property
- **THEN** the web shows the value at once and posts `{…onChange.payload, properties: {<name>: <value>}}` with that property alone
- **AND** if the action fails the property shows its old value again

#### Scenario: A composer posts what changed

- **WHEN** a person submits a `compose` node after setting a title, a body and one property away from its starting value
- **THEN** the web posts `submit.action` with the title and body under their names and `properties` holding only that property

#### Scenario: Creating more

- **WHEN** "Create more" is on and the action's result says to navigate
- **THEN** the web stays where it is and empties the composer for the next one

#### Scenario: A page in a dialog

- **WHEN** a person presses a `link` with `dialog` that names a page of the same extension
- **THEN** the web renders that page in a dialog over the current one with the prop `dialog: true`
- **AND** the dialog closes when the web goes anywhere, such as an action result's `navigate`

#### Scenario: A shortcut

- **WHEN** a person presses a link's `shortcut` key with no modifier while no field or dialog has focus
- **THEN** the web follows the link

#### Scenario: Old documents

- **WHEN** a document has none of the new nodes or fields
- **THEN** the forge accepts it and the web renders it as before

#### Scenario: Entity panels

- **WHEN** an entity's page renders a `split`
- **THEN** the web shows the entity's panels at the end of the split's aside
