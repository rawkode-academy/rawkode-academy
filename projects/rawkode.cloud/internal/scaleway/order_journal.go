package scaleway

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"

	baremetal "github.com/scaleway/scaleway-sdk-go/api/baremetal/v1"
	"github.com/scaleway/scaleway-sdk-go/scw"
)

// One persistent provisioning authority per project. Never create, expire,
// truncate or reset it implicitly, including after deletion of a server.
const pending = "pending.json"

var serverName = regexp.MustCompile("^[a-z0-9][a-z0-9-]{0,62}$")
var uuid = regexp.MustCompile("^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$")

func validID(s string) bool {
	return uuid.MatchString(s) && s != "00000000-0000-0000-0000-000000000000"
}

type orderRecord struct {
	Project, Name, OfferName, NetworkID, ReservationID, PrivateIP, Tag string
	Zone                                                               scw.Zone
	Approval                                                           OrderApproval
	Quote                                                              quote
	RequestedAt                                                        time.Time
	ServerID                                                           string `json:",omitempty"`
}

func receipt(name string) string { return "order-" + name + ".json" }

func orderDir(project string) (string, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return "", err
	}
	dir := filepath.Join(home, ".local", "state", "rawkode-cloud")
	info, err := os.Lstat(dir)
	if err != nil || !info.IsDir() || info.Mode().Perm() != 0700 {
		return "", fmt.Errorf("require existing private 0700 order journal at %s on the provisioning host", dir)
	}
	authority, err := readRecord(dir, "authority")
	if err != nil || !validID(project) || strings.TrimSpace(string(authority)) != project {
		return "", fmt.Errorf("order journal authority must match the Scaleway project")
	}
	return dir, nil
}

func readRecord(dir, name string) ([]byte, error) {
	path := filepath.Join(dir, name)
	info, err := os.Lstat(path)
	if err != nil || !info.Mode().IsRegular() || info.Mode().Perm() != 0600 {
		return nil, fmt.Errorf("require private 0600 journal record %s", name)
	}
	return os.ReadFile(path)
}

// CheckOrderJournal is read-only. Run before preparatory writes and again at
// the provider boundary. A partial file is still an outstanding claim.
func CheckOrderJournal(project, name string) error {
	if !serverName.MatchString(name) {
		return fmt.Errorf("invalid order name")
	}
	dir, err := orderDir(project)
	if err != nil {
		return err
	}
	for _, key := range []string{pending, receipt(name)} {
		if _, err := os.Lstat(filepath.Join(dir, key)); !errors.Is(err, os.ErrNotExist) {
			return fmt.Errorf("order journal %s exists or is unreadable: reconcile with Scaleway before ordering", key)
		}
	}
	return nil
}

func syncDirectory(dir string) error {
	f, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer f.Close()
	return f.Sync()
}

// O_EXCL serializes competing commands. Persist both file and directory
// before the next external effect. Keep partial records on every failure.
func persist(dir, key string, r orderRecord) error {
	f, err := os.OpenFile(filepath.Join(dir, key), os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return err
	}
	if err = json.NewEncoder(f).Encode(r); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	return syncDirectory(dir)
}

func (r orderRecord) matches(s *baremetal.Server) bool {
	return s != nil && r.ServerID == s.ID && validID(s.ID) && s.Name == r.Name &&
		s.ProjectID == r.Project && s.Zone == r.Zone && s.OfferID == r.Approval.OfferID &&
		r.Tag != "" && slices.Contains(s.Tags, r.Tag)
}

// A stale list or a renamed server must not free a slot. The production
// project/zone is dedicated to this fleet. Unknown legacy state needs review.
func checkFleet(ctx context.Context, client *Client, dir, project string, zone scw.Zone) error {
	_, err := readFleet(ctx, client, dir, project, zone)
	return err
}

func readFleet(ctx context.Context, client *Client, dir, project string, zone scw.Zone) (map[string]orderRecord, error) {
	byName := map[string]orderRecord{}
	live, err := client.Baremetal.ListServers(&baremetal.ListServersRequest{Zone: zone, ProjectID: &project}, scw.WithAllPages(), scw.WithContext(ctx))
	if err != nil {
		return nil, fmt.Errorf("check project inventory: %w", err)
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil, err
	}
	byID := map[string]orderRecord{}
	for _, entry := range entries {
		if entry.Name() == "authority" {
			continue
		}
		b, err := readRecord(dir, entry.Name())
		var r orderRecord
		if err != nil || json.Unmarshal(b, &r) != nil || !validID(r.ServerID) || r.Project != project || r.Zone != zone ||
			!serverName.MatchString(r.Name) || entry.Name() != receipt(r.Name) || byID[r.ServerID].ServerID != "" {
			return nil, fmt.Errorf("unrecognized or incomplete journal record %s: reconcile manually", entry.Name())
		}
		byID[r.ServerID] = r
	}
	for _, s := range live.Servers {
		if s == nil || !byID[s.ID].matches(s) {
			return nil, fmt.Errorf("unmatched Scaleway server: reconcile inventory with order receipts")
		}
		if byName[s.Name].ServerID != "" {
			return nil, fmt.Errorf("duplicate provider name %s", s.Name)
		}
		byName[s.Name] = byID[s.ID]
		delete(byID, s.ID)
	}
	if len(byID) != 0 {
		return nil, fmt.Errorf("server missing from inventory: reconcile order receipts")
	}
	return byName, nil
}

func claimOrder(dir string, r *orderRecord) error {
	var nonce [16]byte
	rand.Read(nonce[:])
	r.Tag = "rkc-" + hex.EncodeToString(nonce[:])
	r.RequestedAt = time.Now().UTC()
	if err := persist(dir, pending, *r); err != nil {
		return fmt.Errorf("cannot claim pending order: %w", err)
	}
	// A previous process could have completed since the read-only preflight.
	if _, err := os.Lstat(filepath.Join(dir, receipt(r.Name))); !errors.Is(err, os.ErrNotExist) {
		return fmt.Errorf("order slot already recorded or unreadable: manual reconciliation required")
	}
	return nil
}

func finishOrder(dir string) error {
	if err := os.Remove(filepath.Join(dir, pending)); err != nil {
		return err
	}
	return syncDirectory(dir)
}
