<!--
	Comptes désignés et paramétrage de prélèvement des règles de suggestion.

	Un mécanisme, pas une thèse comptable (ADR 0034 point 10, B5) : le dossier désigne le compte de chaque rôle
	(charge de prélèvement, dette collectée), AUCUN compte par défaut n'est suggéré tant que le fiscaliste n'a pas
	tranché ; une règle de suggestion de relevé porte un paramétrage versionné en ajout seul (code du prélèvement,
	rôle, exonération déclarée, compte des frais). Taux, plafond, assiette et exonérations viennent des
	paramètres fiscaux du pays du dossier à la date de l'opération, jamais d'ici.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		designerComptePrelevement,
		estCodePrelevement,
		publierParametrage,
		ROLES_PRELEVEMENT,
		type PageParametrages,
		type PrelevementRegle,
		type RolePrelevement,
		type RoleDesigne
	} from '#lib/api/prelevements.ts';
	import type { Compte } from '#lib/api/referentiel.ts';
	import type { Resultat } from '#lib/api/resultat.ts';
	import type { RegleReleve } from '#lib/api/releves.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { libelleRolePrelevement } from '#lib/prelevements.ts';
	import '#lib/styles/editions.css';
	import { tick } from 'svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		comptes: Resultat<{ roles: RoleDesigne[] }>;
		parametrages: Resultat<PageParametrages>;
		regles: readonly RegleReleve[];
		plan: readonly Compte[];
		peutParametrer: boolean;
		onmaj: () => void;
	}

	let { cabinet, dossier, comptes, parametrages, regles, plan, peutParametrer, onmaj }: Props =
		$props();

	interface Ligne {
		code: string;
		role: RolePrelevement;
		exoneration: string;
	}

	let regle = $state('');
	let actif = $state(true);
	let lignes = $state<Ligne[]>([{ code: '', role: 'charge_prelevement', exoneration: '' }]);
	let compteFrais = $state('');
	let designation = $state<Record<string, string>>({});
	let tente = $state(false);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let fait = $state<string | null>(null);
	let zone = $state<HTMLElement>();

	const candidats = $derived(plan.filter((c) => c.actif && c.mouvement && c.collectif !== true));
	const nomRegle = (id: string) => regles.find((r) => r.id === id)?.nom ?? '—';
	const problemes = $derived.by(() => {
		const p: string[] = [];
		if (regle === '') p.push('Choisissez la règle de suggestion à paramétrer.');
		if (lignes.length === 0) p.push('Ajoutez au moins un prélèvement.');
		if (lignes.some((l) => !estCodePrelevement(l.code.trim()))) {
			p.push('Un code de prélèvement est vide ou invalide (majuscules, chiffres, « _ » et « - »).');
		}
		if (
			lignes.some((l) => l.exoneration.trim() !== '' && !estCodePrelevement(l.exoneration.trim()))
		) {
			p.push('Un code d’exonération est invalide.');
		}
		return p;
	});

	async function lancer(travail: () => Promise<string>): Promise<void> {
		erreur = null;
		fait = null;
		if (enCours) return;
		enCours = true;
		try {
			fait = await travail();
			onmaj();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}

	const designer = (role: RolePrelevement) =>
		lancer(async () => {
			await designerComptePrelevement(api, cabinet, dossier, role, designation[role] ?? '');
			designation = { ...designation, [role]: '' };
			return 'Compte désigné.';
		});

	async function publier(e: SubmitEvent): Promise<void> {
		e.preventDefault();
		tente = true;
		if (problemes.length > 0) return;
		await lancer(async () => {
			const prelevements: PrelevementRegle[] = lignes.map((l) => ({
				code: l.code.trim(),
				role: l.role,
				exoneration: l.exoneration.trim() === '' ? null : l.exoneration.trim()
			}));
			const rendu = await publierParametrage(api, cabinet, dossier, regle, {
				actif,
				prelevements,
				compte_frais: compteFrais === '' ? null : compteFrais
			});
			tente = false;
			return `Paramétrage enregistré : version ${rendu.version}.`;
		});
	}
</script>

<section aria-labelledby="titre-param-prelevements">
	<h2 id="titre-param-prelevements">Prélèvements : comptes et paramétrage</h2>
	<p class="aide">
		Le dossier choisit : aucun compte n’est suggéré ni posé par défaut. Tant que le compte d’un rôle
		utilisé n’est pas désigné, une proposition est refusée. À confirmer par le fiscaliste.
	</p>
	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}<MessageMetier {erreur} contexte="L’enregistrement n’a pas été fait." />{/if}
		{#if fait}<div class="message message-succes" role="status"><p>{fait}</p></div>{/if}
	</div>

	<h3>Comptes désignés</h3>
	{#if !comptes.ok}
		<MessageErreur erreur={comptes.erreur} contexte="Les comptes désignés n’ont pas pu être lus." />
	{:else}
		<ul>
			{#each comptes.valeur.roles as r (r.role)}
				<li>
					{libelleRolePrelevement(r.role)} :
					{#if r.designe === null}
						<strong>non désigné</strong>
					{:else}
						<span class="mono">{r.designe.compte}</span> (version {r.designe.version})
					{/if}
					{#if peutParametrer && ROLES_PRELEVEMENT.some((x) => x === r.role)}
						<div class="champ">
							<label for={`role-${r.role}`}>Désigner le compte</label>
							<select id={`role-${r.role}`} bind:value={designation[r.role]}>
								<option value="">— Choisir un compte —</option>
								{#each candidats as c (c.id)}
									<option value={c.numero}>{c.numero} — {c.intitule}</option>
								{/each}
							</select>
							<button
								type="button"
								class="bouton bouton-secondaire"
								disabled={enCours || (designation[r.role] ?? '') === ''}
								onclick={() => designer(r.role as RolePrelevement)}
							>
								Désigner
							</button>
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}

	<h3>Paramétrage des règles</h3>
	{#if !parametrages.ok}
		<MessageErreur
			erreur={parametrages.erreur}
			contexte="Les paramétrages n’ont pas pu être lus."
		/>
	{:else if parametrages.valeur.parametrages.length === 0}
		<p>Aucune règle de suggestion ne porte de paramétrage de prélèvement.</p>
	{:else}
		<div class="defilement" role="region" aria-label="Paramétrages de prélèvement">
			<table class="table-edition">
				<caption>Paramétrages de prélèvement (dernière version de chaque règle)</caption>
				<thead>
					<tr>
						<th scope="col">Règle</th>
						<th scope="col">Version</th>
						<th scope="col">État</th>
						<th scope="col">Prélèvements</th>
						<th scope="col">Compte des frais</th>
					</tr>
				</thead>
				<tbody>
					{#each parametrages.valeur.parametrages as p (p.id)}
						<tr>
							<th scope="row"><bdi>{nomRegle(p.id)}</bdi></th>
							<td>{p.version}</td>
							<td>{p.actif ? 'Actif' : 'Inactif'}</td>
							<td>
								{#each p.parametrage.prelevements as x (x.code)}
									<div>
										<span class="mono">{x.code}</span> — {libelleRolePrelevement(x.role)}
										{x.exoneration ? `, exonération ${x.exoneration}` : ''}
									</div>
								{/each}
							</td>
							<td class="mono">{p.parametrage.compte_frais ?? '—'}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}

	{#if peutParametrer}
		<h3>Publier un paramétrage</h3>
		<form onsubmit={publier} novalidate>
			<div class="grille-filtre">
				<div class="champ">
					<label for="param-regle">Règle de suggestion</label>
					<select id="param-regle" bind:value={regle}>
						<option value="">— Choisir une règle —</option>
						{#each regles as r (r.id)}<option value={r.id}>{r.nom}</option>{/each}
					</select>
				</div>
				<div class="champ">
					<label for="param-frais">Compte des frais (facultatif)</label>
					<select id="param-frais" bind:value={compteFrais}>
						<option value="">Aucun</option>
						{#each candidats as c (c.id)}<option value={c.numero}>
								{c.numero} — {c.intitule}
							</option>{/each}
					</select>
				</div>
			</div>
			<label class="choix-bom">
				<input type="checkbox" bind:checked={actif} /> Paramétrage actif
			</label>
			<fieldset class="groupe">
				<legend>Prélèvements de la règle</legend>
				{#each lignes as l, i (i)}
					<div class="grille-filtre">
						<div class="champ">
							<label for={`param-code-${i}`}>
								Code du prélèvement (code générique du socle fiscal)
							</label>
							<input id={`param-code-${i}`} type="text" bind:value={l.code} autocomplete="off" />
						</div>
						<div class="champ">
							<label for={`param-role-${i}`}>Rôle du compte</label>
							<select id={`param-role-${i}`} bind:value={l.role}>
								{#each ROLES_PRELEVEMENT as r (r)}
									<option value={r}>{libelleRolePrelevement(r)}</option>
								{/each}
							</select>
						</div>
						<div class="champ">
							<label for={`param-exo-${i}`}>Exonération déclarée (code, facultatif)</label>
							<input
								id={`param-exo-${i}`}
								type="text"
								bind:value={l.exoneration}
								autocomplete="off"
							/>
						</div>
						<button
							type="button"
							class="bouton bouton-secondaire"
							disabled={lignes.length <= 1}
							onclick={() => (lignes = lignes.filter((_, j) => j !== i))}
						>
							Retirer ce prélèvement
						</button>
					</div>
				{/each}
				<button
					type="button"
					class="bouton bouton-secondaire"
					onclick={() =>
						(lignes = [...lignes, { code: '', role: 'charge_prelevement', exoneration: '' }])}
				>
					Ajouter un prélèvement
				</button>
			</fieldset>
			{#if tente && problemes.length > 0}
				<ul class="message message-erreur" role="alert">
					{#each problemes as p (p)}<li>{p}</li>{/each}
				</ul>
			{/if}
			<button type="submit" class="bouton" disabled={enCours}>Publier la version</button>
		</form>
	{/if}
</section>
